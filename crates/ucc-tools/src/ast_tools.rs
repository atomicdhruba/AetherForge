//! Embedded `tree-sitter` AST RepoMap and symbol search for Rust, TypeScript, TSX, JavaScript, and Python.

use std::collections::BTreeMap;
use std::path::Path;

use ignore::WalkBuilder;
use tree_sitter::{Language, Node, Parser};
use ucc_core::{RepoMapSummary, Result, SymbolInfo};

use crate::checkpoint::display_rel_path;

#[derive(Clone, Copy)]
enum AstLang {
    Rust,
    TypeScript,
    Tsx,
    JavaScript,
    Python,
}

impl AstLang {
    fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "rs" => Some(AstLang::Rust),
            "ts" | "mts" | "cts" => Some(AstLang::TypeScript),
            "tsx" => Some(AstLang::Tsx),
            "js" | "jsx" | "mjs" | "cjs" => Some(AstLang::JavaScript),
            "py" => Some(AstLang::Python),
            _ => None,
        }
    }

    fn language(self) -> Language {
        match self {
            AstLang::Rust => tree_sitter_rust::LANGUAGE.into(),
            AstLang::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            AstLang::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
            AstLang::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
            AstLang::Python => tree_sitter_python::LANGUAGE.into(),
        }
    }
}

/// Parse a single source snippet and extract symbols.
pub fn extract_symbols_from_source(path: &Path, rel_path: &str, source: &str) -> Vec<SymbolInfo> {
    let Some(lang_kind) = AstLang::from_path(path) else {
        return Vec::new();
    };
    let mut parser = Parser::new();
    if parser.set_language(&lang_kind.language()).is_err() {
        return Vec::new();
    }
    let Some(tree) = parser.parse(source, None) else {
        return Vec::new();
    };
    let bytes = source.as_bytes();
    let mut out = Vec::new();
    collect_symbols(tree.root_node(), bytes, lang_kind, rel_path, &mut out);
    out
}

fn collect_symbols(
    node: Node<'_>,
    src: &[u8],
    lang: AstLang,
    rel_path: &str,
    out: &mut Vec<SymbolInfo>,
) {
    let kind = node.kind();
    let symbol_info = match lang {
        AstLang::Rust => match kind {
            "function_item" => make_sym(node, src, rel_path, "function", &["name"]),
            "struct_item" => make_sym(node, src, rel_path, "struct", &["name"]),
            "enum_item" => make_sym(node, src, rel_path, "enum", &["name"]),
            "trait_item" => make_sym(node, src, rel_path, "trait", &["name"]),
            "type_item" => make_sym(node, src, rel_path, "type", &["name"]),
            "const_item" | "static_item" => make_sym(node, src, rel_path, "const", &["name"]),
            "mod_item" => make_sym(node, src, rel_path, "mod", &["name"]),
            "impl_item" => make_rust_impl_sym(node, src, rel_path),
            _ => None,
        },
        AstLang::TypeScript | AstLang::Tsx | AstLang::JavaScript => match kind {
            "function_declaration" | "generator_function_declaration" => {
                make_sym(node, src, rel_path, "function", &["name"])
            }
            "class_declaration" => make_sym(node, src, rel_path, "class", &["name"]),
            "interface_declaration" => make_sym(node, src, rel_path, "interface", &["name"]),
            "type_alias_declaration" => make_sym(node, src, rel_path, "type", &["name"]),
            "enum_declaration" => make_sym(node, src, rel_path, "enum", &["name"]),
            "method_definition" => make_sym(node, src, rel_path, "method", &["name"]),
            "lexical_declaration" => make_js_const_arrow_sym(node, src, rel_path),
            _ => None,
        },
        AstLang::Python => match kind {
            "function_definition" => {
                let sym_kind = if is_inside_class(node) {
                    "method"
                } else {
                    "function"
                };
                make_sym(node, src, rel_path, sym_kind, &["name"])
            }
            "class_definition" => make_sym(node, src, rel_path, "class", &["name"]),
            _ => None,
        },
    };

    if let Some(sym) = symbol_info {
        out.push(sym);
    }

    let recurse = match lang {
        AstLang::Rust => matches!(kind, "source_file" | "impl_item" | "declaration_list" | "mod_item" | "trait_item"),
        AstLang::TypeScript | AstLang::Tsx | AstLang::JavaScript => matches!(
            kind,
            "program" | "export_statement" | "class_declaration" | "class_body" | "statement_block"
        ),
        AstLang::Python => matches!(
            kind,
            "module" | "class_definition" | "block" | "decorated_definition"
        ),
    };

    if recurse {
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            collect_symbols(child, src, lang, rel_path, out);
        }
    }
}

fn is_inside_class(node: Node<'_>) -> bool {
    let mut cur = node.parent();
    while let Some(p) = cur {
        if p.kind() == "class_definition" {
            return true;
        }
        cur = p.parent();
    }
    false
}

fn node_text<'a>(node: Node<'_>, src: &'a [u8]) -> &'a str {
    node.utf8_text(src).unwrap_or("")
}

fn compact_signature(node: Node<'_>, src: &[u8]) -> Option<String> {
    let raw = node_text(node, src);
    let first_line = raw.lines().next()?.trim();
    let trimmed = first_line
        .trim_end_matches('{')
        .trim_end_matches(':')
        .trim();
    if trimmed.is_empty() {
        return None;
    }
    let clipped: String = trimmed.chars().take(120).collect();
    Some(if trimmed.chars().count() > 120 {
        format!("{clipped}…")
    } else {
        clipped
    })
}

fn make_sym(
    node: Node<'_>,
    src: &[u8],
    rel_path: &str,
    sym_kind: &str,
    name_fields: &[&str],
) -> Option<SymbolInfo> {
    let name_node = name_fields
        .iter()
        .find_map(|f| node.child_by_field_name(f))?;
    let name = node_text(name_node, src).trim().to_string();
    if name.is_empty() {
        return None;
    }
    Some(SymbolInfo {
        name,
        kind: sym_kind.to_string(),
        file_path: rel_path.to_string(),
        line: (node.start_position().row + 1) as u32,
        end_line: (node.end_position().row + 1) as u32,
        signature: compact_signature(node, src),
    })
}

fn make_rust_impl_sym(node: Node<'_>, src: &[u8], rel_path: &str) -> Option<SymbolInfo> {
    let ty = node.child_by_field_name("type")?;
    let ty_text = node_text(ty, src).trim();
    let name = if let Some(tr) = node.child_by_field_name("trait") {
        format!("{} for {}", node_text(tr, src).trim(), ty_text)
    } else {
        ty_text.to_string()
    };
    Some(SymbolInfo {
        name,
        kind: "impl".to_string(),
        file_path: rel_path.to_string(),
        line: (node.start_position().row + 1) as u32,
        end_line: (node.end_position().row + 1) as u32,
        signature: compact_signature(node, src),
    })
}

fn make_js_const_arrow_sym(node: Node<'_>, src: &[u8], rel_path: &str) -> Option<SymbolInfo> {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.kind() != "variable_declarator" {
            continue;
        }
        let val = child.child_by_field_name("value")?;
        if matches!(val.kind(), "arrow_function" | "function_expression" | "function") {
            let name_node = child.child_by_field_name("name")?;
            let name = node_text(name_node, src).trim().to_string();
            if !name.is_empty() {
                return Some(SymbolInfo {
                    name,
                    kind: "function".to_string(),
                    file_path: rel_path.to_string(),
                    line: (node.start_position().row + 1) as u32,
                    end_line: (node.end_position().row + 1) as u32,
                    signature: compact_signature(node, src),
                });
            }
        }
    }
    None
}

/// Build a compact AST RepoMap across supported source files in `workspace`.
pub fn build_repo_map_impl(
    workspace: &Path,
    max_files: usize,
    max_symbols: usize,
) -> Result<RepoMapSummary> {
    let max_files = if max_files == 0 { 120 } else { max_files };
    let max_symbols = if max_symbols == 0 { 600 } else { max_symbols };

    let walker = WalkBuilder::new(workspace)
        .hidden(false)
        .git_ignore(true)
        .git_exclude(true)
        .ignore(true)
        .build();

    let mut symbols: Vec<SymbolInfo> = Vec::new();
    let mut file_count = 0usize;
    let mut truncated = false;

    for entry in walker.flatten() {
        let path = entry.path();
        if !path.is_file() || AstLang::from_path(path).is_none() {
            continue;
        }
        if file_count >= max_files || symbols.len() >= max_symbols {
            truncated = true;
            break;
        }
        let Ok(source) = std::fs::read_to_string(path) else {
            continue;
        };
        if source.len() > 512_000 {
            continue;
        }
        let rel = display_rel_path(workspace, path);
        let file_syms = extract_symbols_from_source(path, &rel, &source);
        if !file_syms.is_empty() {
            file_count += 1;
            let remaining = max_symbols.saturating_sub(symbols.len());
            if file_syms.len() > remaining {
                symbols.extend(file_syms.into_iter().take(remaining));
                truncated = true;
                break;
            }
            symbols.extend(file_syms);
        }
    }

    let formatted = format_repo_map(&symbols, truncated);
    Ok(RepoMapSummary {
        workspace_path: workspace.to_string_lossy().to_string(),
        file_count,
        symbol_count: symbols.len(),
        symbols,
        formatted,
        truncated,
    })
}

/// Search symbols across the workspace by case-insensitive substring match.
pub fn find_symbols_impl(workspace: &Path, query: &str) -> Result<Vec<SymbolInfo>> {
    let q = query.trim().to_ascii_lowercase();
    let map = build_repo_map_impl(workspace, 400, 4000)?;
    if q.is_empty() {
        return Ok(map.symbols.into_iter().take(100).collect());
    }
    let mut hits: Vec<SymbolInfo> = map
        .symbols
        .into_iter()
        .filter(|s| {
            s.name.to_ascii_lowercase().contains(&q)
                || s.kind.to_ascii_lowercase().contains(&q)
                || s.signature
                    .as_deref()
                    .map(|sig| sig.to_ascii_lowercase().contains(&q))
                    .unwrap_or(false)
        })
        .collect();
    hits.sort_by(|a, b| {
        let a_exact = a.name.to_ascii_lowercase() == q;
        let b_exact = b.name.to_ascii_lowercase() == q;
        let a_prefix = a.name.to_ascii_lowercase().starts_with(&q);
        let b_prefix = b.name.to_ascii_lowercase().starts_with(&q);
        b_exact
            .cmp(&a_exact)
            .then_with(|| b_prefix.cmp(&a_prefix))
            .then_with(|| a.file_path.cmp(&b.file_path))
            .then_with(|| a.line.cmp(&b.line))
    });
    hits.truncate(100);
    Ok(hits)
}

fn format_repo_map(symbols: &[SymbolInfo], truncated: bool) -> String {
    let mut by_file: BTreeMap<&str, Vec<&SymbolInfo>> = BTreeMap::new();
    for s in symbols {
        by_file.entry(s.file_path.as_str()).or_default().push(s);
    }
    let mut out = String::new();
    for (file, syms) in by_file {
        out.push_str(&format!("{file}:\n"));
        for s in syms {
            if let Some(sig) = &s.signature {
                out.push_str(&format!("  L{}: [{}] {}\n", s.line, s.kind, sig));
            } else {
                out.push_str(&format!("  L{}: [{}] {}\n", s.line, s.kind, s.name));
            }
        }
    }
    if truncated {
        out.push_str("... [repo map truncated]\n");
    }
    out
}
