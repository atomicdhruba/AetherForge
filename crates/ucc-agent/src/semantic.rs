//! Local semantic codebase RAG: symbol-aligned chunking, FreeLLMAPI `/v1/embeddings`
//! with deterministic offline hash fallback, cosine search, and optional `/v1/rerank`.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use chrono::Utc;
use ucc_core::{EmbeddingChunkHit, FileTreeEntry, Result, SemanticIndexStatus, UccError};

use crate::AgentRuntime;

const LOCAL_HASH_DIM: usize = 256;
const MAX_INDEXED_FILES: usize = 200;
const MAX_FILE_BYTES: u64 = 200_000;
const MAX_CHUNKS: usize = 600;
const WINDOW_LINES: usize = 60;
const WINDOW_OVERLAP: usize = 10;
const EMBED_BATCH_SIZE: usize = 32;

#[derive(Debug, Clone, Default)]
pub(crate) struct SemanticIndexMeta {
    pub(crate) model: Option<String>,
    pub(crate) last_indexed_at: Option<String>,
    pub(crate) indexing: bool,
}

#[derive(Debug, Clone)]
struct CodeChunk {
    file_path: String,
    start_line: u32,
    end_line: u32,
    symbol_name: String,
    content: String,
}

fn is_indexable_path(rel: &str) -> bool {
    let lower = rel.to_ascii_lowercase();
    if lower.contains("node_modules/")
        || lower.contains("/target/")
        || lower.starts_with("target/")
        || lower.contains("/dist/")
        || lower.starts_with("dist/")
        || lower.contains("/.git/")
        || lower.starts_with(".git/")
        || lower.contains(".ucc-worktrees/")
    {
        return false;
    }
    let ext = Path::new(&lower)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    matches!(
        ext,
        "rs" | "ts"
            | "tsx"
            | "js"
            | "jsx"
            | "mjs"
            | "cjs"
            | "py"
            | "go"
            | "java"
            | "kt"
            | "cs"
            | "cpp"
            | "c"
            | "h"
            | "hpp"
            | "toml"
            | "json"
            | "yaml"
            | "yml"
            | "md"
            | "sql"
            | "css"
            | "html"
            | "sh"
            | "ps1"
    )
}

fn flatten_files(entries: &[FileTreeEntry], out: &mut Vec<String>) {
    for e in entries {
        if out.len() >= MAX_INDEXED_FILES {
            return;
        }
        if e.is_dir {
            if let Some(ref children) = e.children {
                flatten_files(children, out);
            }
        } else if e.size.unwrap_or(0) <= MAX_FILE_BYTES && is_indexable_path(&e.path) {
            out.push(e.path.replace('\\', "/"));
        }
    }
}

fn collect_chunks(runtime: &AgentRuntime, workspace: &Path) -> Vec<CodeChunk> {
    let mut chunks = Vec::new();
    let mut covered_files: HashSet<String> = HashSet::new();

    // 1. Prefer symbol-aligned chunks from tree-sitter RepoMap.
    if let Ok(repo_map) = runtime.tools().build_repo_map(workspace, 150, 800) {
        let mut content_cache: HashMap<String, Vec<String>> = HashMap::new();
        for sym in repo_map.symbols {
            if chunks.len() >= MAX_CHUNKS {
                break;
            }
            let rel = sym.file_path.replace('\\', "/");
            if !is_indexable_path(&rel) {
                continue;
            }
            let lines = match content_cache.get(&rel) {
                Some(l) => l,
                None => {
                    let Ok(text) = runtime.tools().read_workspace_file(workspace, &rel) else {
                        continue;
                    };
                    let split: Vec<String> = text.lines().map(ToOwned::to_owned).collect();
                    content_cache.insert(rel.clone(), split);
                    content_cache.get(&rel).unwrap()
                }
            };
            if lines.is_empty() {
                continue;
            }
            let start = sym.line.saturating_sub(1) as usize;
            let end_inclusive = (sym.end_line.max(sym.line) as usize).min(lines.len());
            if start >= lines.len() || start >= end_inclusive {
                continue;
            }
            let capped_end = end_inclusive.min(start + 120);
            let body = lines[start..capped_end].join("\n");
            if body.trim().is_empty() {
                continue;
            }
            covered_files.insert(rel.clone());
            chunks.push(CodeChunk {
                file_path: rel,
                start_line: (start + 1) as u32,
                end_line: capped_end as u32,
                symbol_name: sym.name,
                content: body.chars().take(2400).collect(),
            });
        }
    }

    // 2. Fallback fixed-line sliding windows for uncovered files.
    if chunks.len() < MAX_CHUNKS {
        if let Ok(tree) = runtime.tools().list_workspace_files(workspace, 8) {
            let mut files = Vec::new();
            flatten_files(&tree, &mut files);
            for rel in files {
                if chunks.len() >= MAX_CHUNKS {
                    break;
                }
                if covered_files.contains(&rel) {
                    continue;
                }
                let Ok(text) = runtime.tools().read_workspace_file(workspace, &rel) else {
                    continue;
                };
                let lines: Vec<&str> = text.lines().collect();
                if lines.is_empty() {
                    continue;
                }
                let mut start = 0usize;
                while start < lines.len() && chunks.len() < MAX_CHUNKS {
                    let end = (start + WINDOW_LINES).min(lines.len());
                    let body = lines[start..end].join("\n");
                    if !body.trim().is_empty() {
                        chunks.push(CodeChunk {
                            file_path: rel.clone(),
                            start_line: (start + 1) as u32,
                            end_line: end as u32,
                            symbol_name: format!("lines {}-{}", start + 1, end),
                            content: body.chars().take(2400).collect(),
                        });
                    }
                    if end == lines.len() {
                        break;
                    }
                    start = end.saturating_sub(WINDOW_OVERLAP);
                }
            }
        }
    }

    chunks
}

/// Deterministic normalized 256-dim hash embedding (tokens + char trigrams) for offline fallback.
pub fn local_hash_embedding(text: &str) -> Vec<f32> {
    let mut vec = vec![0.0f32; LOCAL_HASH_DIM];
    let lower = text.to_ascii_lowercase();

    for token in lower
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|t| t.len() >= 2)
    {
        let h = fnv1a_hash(token.as_bytes());
        let idx = (h as usize) % LOCAL_HASH_DIM;
        let sign = if (h >> 63) == 0 { 1.0 } else { -1.0 };
        vec[idx] += sign * 1.5;

        // Add character trigrams for identifier prefix/substring recall.
        let bytes = token.as_bytes();
        if bytes.len() >= 3 {
            for win in bytes.windows(3) {
                let th = fnv1a_hash(win);
                let tidx = (th as usize) % LOCAL_HASH_DIM;
                let tsign = if (th >> 63) == 0 { 1.0 } else { -1.0 };
                vec[tidx] += tsign * 0.35;
            }
        }
    }

    let norm = vec.iter().map(|v| v * v).sum::<f32>().sqrt();
    if norm > 0.0 {
        for v in &mut vec {
            *v /= norm;
        }
    }
    vec
}

fn fnv1a_hash(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    if a.is_empty() || a.len() != b.len() {
        return 0.0;
    }
    let mut dot = 0.0f32;
    let mut na = 0.0f32;
    let mut nb = 0.0f32;
    for (x, y) in a.iter().zip(b.iter()) {
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    let denom = na.sqrt() * nb.sqrt();
    if denom == 0.0 {
        0.0
    } else {
        dot / denom
    }
}

async fn embed_texts_with_fallback(
    runtime: &AgentRuntime,
    texts: &[String],
    embedding_model: Option<&str>,
) -> (Vec<Vec<f32>>, String) {
    let gw = runtime.gateway_arc();
    if !texts.is_empty() {
        let mut remote_vecs: Vec<Vec<f32>> = Vec::with_capacity(texts.len());
        let mut remote_ok = true;
        for batch in texts.chunks(EMBED_BATCH_SIZE) {
            match gw.create_embeddings(embedding_model, batch.to_vec()).await {
                Ok(vecs) if vecs.len() == batch.len() && vecs.iter().all(|v| !v.is_empty()) => {
                    remote_vecs.extend(vecs);
                }
                _ => {
                    remote_ok = false;
                    break;
                }
            }
        }
        if remote_ok {
            let model_name = embedding_model
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("gateway-embeddings")
                .to_string();
            return (remote_vecs, model_name);
        }
    }

    let local_vecs = texts.iter().map(|t| local_hash_embedding(t)).collect();
    (local_vecs, "local-hash".to_string())
}

pub async fn semantic_index_workspace_impl(
    runtime: &AgentRuntime,
    workspace_path: &str,
    embedding_model: Option<&str>,
) -> Result<SemanticIndexStatus> {
    let ws = Path::new(workspace_path);
    if !ws.is_dir() {
        return Err(UccError::InvalidInput(format!(
            "Workspace path is not a directory: {workspace_path}"
        )));
    }

    {
        let mut meta = runtime.state.semantic_meta.lock().await;
        meta.entry(workspace_path.to_string()).or_default().indexing = true;
    }

    let chunks = collect_chunks(runtime, ws);
    let inputs: Vec<String> = chunks
        .iter()
        .map(|c| format!("{}\n{}\n{}", c.file_path, c.symbol_name, c.content))
        .collect();
    let (embeddings, used_model) = embed_texts_with_fallback(runtime, &inputs, embedding_model).await;

    let rows: Vec<(String, u32, u32, String, String, Vec<f32>)> = chunks
        .into_iter()
        .zip(embeddings.into_iter())
        .map(|(c, emb)| {
            (
                c.file_path,
                c.start_line,
                c.end_line,
                c.symbol_name,
                c.content,
                emb,
            )
        })
        .collect();

    runtime.store().clear_semantic_chunks(workspace_path)?;
    if !rows.is_empty() {
        runtime.store().upsert_semantic_chunks(workspace_path, &rows)?;
    }

    let (indexed_files, chunk_count) = runtime.store().count_semantic_chunks(workspace_path)?;
    let now = Utc::now().to_rfc3339();
    {
        let mut meta = runtime.state.semantic_meta.lock().await;
        meta.insert(
            workspace_path.to_string(),
            SemanticIndexMeta {
                model: Some(used_model.clone()),
                last_indexed_at: Some(now.clone()),
                indexing: false,
            },
        );
    }

    Ok(SemanticIndexStatus {
        workspace_path: workspace_path.to_string(),
        indexed_files,
        chunk_count,
        model: Some(used_model),
        last_indexed_at: Some(now),
        indexing: false,
    })
}

pub async fn semantic_search_workspace_impl(
    runtime: &AgentRuntime,
    workspace_path: &str,
    query: &str,
    top_k: usize,
    embedding_model: Option<&str>,
    rerank_model: Option<&str>,
) -> Result<Vec<EmbeddingChunkHit>> {
    let trimmed = query.trim();
    if trimmed.is_empty() || top_k == 0 {
        return Ok(Vec::new());
    }

    let mut stored = runtime.store().list_semantic_chunks(workspace_path)?;
    if stored.is_empty() {
        // Lazily index on first search if the workspace exists.
        if Path::new(workspace_path).is_dir() {
            let _ = semantic_index_workspace_impl(runtime, workspace_path, embedding_model).await?;
            stored = runtime.store().list_semantic_chunks(workspace_path)?;
        }
    }
    if stored.is_empty() {
        return Ok(Vec::new());
    }

    let stored_dim = stored.first().map(|c| c.5.len()).unwrap_or(0);
    let stored_model = {
        let meta = runtime.state.semantic_meta.lock().await;
        meta.get(workspace_path).and_then(|m| m.model.clone())
    };
    let force_local = stored_model.as_deref() == Some("local-hash") || stored_dim == LOCAL_HASH_DIM;
    let query_vec = if force_local {
        local_hash_embedding(trimmed)
    } else {
        let gw = runtime.gateway_arc();
        match gw
            .create_embeddings(embedding_model, vec![trimmed.to_string()])
            .await
        {
            Ok(mut vecs) if !vecs.is_empty() && vecs[0].len() == stored_dim => vecs.remove(0),
            _ => {
                // Dimensions mismatch if fallback needed — re-embed lazily in memory with local hash.
                return Ok(local_hash_rank(trimmed, stored, top_k));
            }
        }
    };

    let mut scored: Vec<(f32, (String, u32, u32, String, String, Vec<f32>))> = stored
        .into_iter()
        .map(|row| {
            let sim = cosine_similarity(&query_vec, &row.5);
            (sim, row)
        })
        .collect();
    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));

    let candidate_count = (top_k.saturating_mul(3)).max(20).min(scored.len());
    let mut candidates: Vec<(f32, (String, u32, u32, String, String, Vec<f32>))> =
        scored.into_iter().take(candidate_count).collect();

    if rerank_model.is_some() || candidates.len() > top_k {
        let docs: Vec<String> = candidates
            .iter()
            .map(|(_, c)| format!("{}\n{}\n{}", c.0, c.3, c.4))
            .collect();
        let gw = runtime.gateway_arc();
        if let Ok(ranked) = gw
            .rerank(trimmed, docs, rerank_model, Some(top_k))
            .await
        {
            let mut hits = Vec::with_capacity(ranked.len().min(top_k));
            for (idx, score) in ranked.into_iter().take(top_k) {
                if let Some((_, c)) = candidates.get(idx) {
                    hits.push(EmbeddingChunkHit {
                        file_path: c.0.clone(),
                        start_line: c.1,
                        end_line: c.2,
                        symbol_name: c.3.clone(),
                        score,
                        content: c.4.clone(),
                    });
                }
            }
            if !hits.is_empty() {
                return Ok(hits);
            }
        }
    }

    candidates.truncate(top_k);
    Ok(candidates
        .into_iter()
        .map(|(score, c)| EmbeddingChunkHit {
            file_path: c.0,
            start_line: c.1,
            end_line: c.2,
            symbol_name: c.3,
            score,
            content: c.4,
        })
        .collect())
}

fn local_hash_rank(
    query: &str,
    stored: Vec<(String, u32, u32, String, String, Vec<f32>)>,
    top_k: usize,
) -> Vec<EmbeddingChunkHit> {
    let q = local_hash_embedding(query);
    let mut scored: Vec<(f32, (String, u32, u32, String, String, Vec<f32>))> = stored
        .into_iter()
        .map(|row| {
            let doc_vec = local_hash_embedding(&format!("{}\n{}\n{}", row.0, row.3, row.4));
            (cosine_similarity(&q, &doc_vec), row)
        })
        .collect();
    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    scored.truncate(top_k);
    scored
        .into_iter()
        .map(|(score, c)| EmbeddingChunkHit {
            file_path: c.0,
            start_line: c.1,
            end_line: c.2,
            symbol_name: c.3,
            score,
            content: c.4,
        })
        .collect()
}

pub async fn semantic_index_status_impl(
    runtime: &AgentRuntime,
    workspace_path: &str,
) -> Result<SemanticIndexStatus> {
    let (indexed_files, chunk_count) = runtime.store().count_semantic_chunks(workspace_path)?;
    let meta = runtime
        .state
        .semantic_meta
        .lock()
        .await
        .get(workspace_path)
        .cloned()
        .unwrap_or_default();
    Ok(SemanticIndexStatus {
        workspace_path: workspace_path.to_string(),
        indexed_files,
        chunk_count,
        model: meta.model,
        last_indexed_at: meta.last_indexed_at,
        indexing: meta.indexing,
    })
}
