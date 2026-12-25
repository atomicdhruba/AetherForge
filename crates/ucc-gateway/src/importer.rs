//! Read-only importer from FreeLLMAPI Desktop's `freeapi.db` + `.encryption-key`,
//! plus live per-key health testing. Never logs plaintext credentials.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::{Duration, Instant};

use reqwest::header::{AUTHORIZATION, CONTENT_TYPE};
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};
use ucc_core::{
    decrypt_secret_hex, parse_hex_key, ImportFreeLlmVaultResult, Result, TestVaultKeyResult,
    UccError, UccStore, UpsertVaultKeyRequest, VaultKeyInfo, VaultModelInput,
};

use crate::vault_providers::{
    builtin_model_quota_metadata, effective_base_url, is_keyless_platform,
    parse_monthly_budget_tokens, split_cloudflare_credential, starter_models_for_platform,
};

fn dedup_key(platform: &str, label: &str, base_url: Option<&str>) -> (String, String, String) {
    (
        platform.trim().to_ascii_lowercase(),
        label.trim().to_ascii_lowercase(),
        base_url
            .map(|s| s.trim().trim_end_matches('/').to_ascii_lowercase())
            .unwrap_or_default(),
    )
}

/// Imports encrypted provider keys and models from FreeLLMAPI Desktop (`freeapi.db` + `.encryption-key`)
/// strictly read-only into `store`. Creates one default app API key if none exist.
pub fn import_freellmapi_vault(
    store: &UccStore,
    source_data_dir: &Path,
) -> Result<ImportFreeLlmVaultResult> {
    let db_path = source_data_dir.join("freeapi.db");
    let key_path = source_data_dir.join(".encryption-key");
    let source_db_path = db_path.to_string_lossy().to_string();

    if !db_path.exists() {
        return Err(UccError::NotFound(format!(
            "FreeLLMAPI database not found at {}",
            db_path.display()
        )));
    }
    if !key_path.exists() {
        return Err(UccError::NotFound(format!(
            "FreeLLMAPI .encryption-key not found at {}",
            key_path.display()
        )));
    }

    let master_hex = std::fs::read_to_string(&key_path)?;
    let source_key = parse_hex_key(&master_hex)?;

    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_with_flags(&db_path, flags)?;
    conn.busy_timeout(Duration::from_millis(5_000))?;

    let mut warnings = Vec::new();
    let mut keys_imported = 0usize;
    let mut keys_skipped = 0usize;

    // Build lookup of existing vault keys for idempotent upsert.
    let mut existing_map: HashMap<(String, String, String), String> = HashMap::new();
    for info in store.list_vault_keys()? {
        existing_map.insert(
            dedup_key(&info.platform, &info.label, info.base_url.as_deref()),
            info.id,
        );
    }

    // Detect optional columns gracefully in case older FreeLLMAPI DB schemas differ.
    let api_key_cols = table_columns(&conn, "api_keys")?;
    let has_last_health_error = api_key_cols.iter().any(|c| c == "last_health_error");
    let err_col = if has_last_health_error {
        "last_health_error"
    } else if api_key_cols.iter().any(|c| c == "last_error") {
        "last_error"
    } else {
        "NULL"
    };
    let base_url_col = if api_key_cols.iter().any(|c| c == "base_url") {
        "base_url"
    } else {
        "NULL"
    };

    let key_sql = format!(
        "SELECT platform, label, encrypted_key, iv, auth_tag, {base_url_col}, enabled, status, {err_col} FROM api_keys"
    );
    let mut key_stmt = conn.prepare(&key_sql)?;
    let key_rows = key_stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, Option<String>>(1)?.unwrap_or_default(),
            row.get::<_, Option<String>>(2)?.unwrap_or_default(),
            row.get::<_, Option<String>>(3)?.unwrap_or_default(),
            row.get::<_, Option<String>>(4)?.unwrap_or_default(),
            row.get::<_, Option<String>>(5)?,
            row.get::<_, i64>(6).unwrap_or(1) != 0,
            row.get::<_, Option<String>>(7)?.unwrap_or_else(|| "untested".to_string()),
            row.get::<_, Option<String>>(8)?,
        ))
    })?;

    for row_res in key_rows {
        let (platform, label, enc_hex, iv_hex, tag_hex, base_url, enabled, status, last_err) =
            match row_res {
                Ok(r) => r,
                Err(e) => {
                    warnings.push(format!("Skipped unreadable api_keys row: {e}"));
                    keys_skipped += 1;
                    continue;
                }
            };

        let decrypted_opt = if enc_hex.trim().is_empty() {
            if is_keyless_platform(&platform) {
                None
            } else {
                warnings.push(format!(
                    "Skipped {platform} ({label}): empty encrypted_key"
                ));
                keys_skipped += 1;
                continue;
            }
        } else {
            match decrypt_secret_hex(&source_key, &enc_hex, &iv_hex, &tag_hex) {
                Ok(pt) => {
                    let trimmed = pt.trim();
                    if trimmed.is_empty() || trimmed == "no-key" {
                        if is_keyless_platform(&platform) {
                            None
                        } else {
                            warnings.push(format!(
                                "Skipped {platform} ({label}): empty credential"
                            ));
                            keys_skipped += 1;
                            continue;
                        }
                    } else {
                        Some(trimmed.to_string())
                    }
                }
                Err(_) => {
                    warnings.push(format!(
                        "Failed to decrypt {platform} ({label}): key/IV mismatch"
                    ));
                    keys_skipped += 1;
                    continue;
                }
            }
        };

        let dkey = dedup_key(&platform, &label, base_url.as_deref());
        let existing_id = existing_map.get(&dkey).cloned();
        let req = UpsertVaultKeyRequest {
            id: existing_id,
            platform: platform.clone(),
            label: Some(label.clone()),
            api_key: decrypted_opt,
            base_url: base_url.clone(),
            enabled: Some(enabled),
            priority: None,
        };
        match store.upsert_vault_key(req) {
            Ok(saved) => {
                let norm_status = match status.as_str() {
                    "healthy" | "error" | "cooldown" | "untested" => status.as_str(),
                    _ => "untested",
                };
                let _ = store.update_vault_key_status(&saved.id, norm_status, last_err.as_deref());
                existing_map.insert(dkey, saved.id);
                keys_imported += 1;
            }
            Err(e) => {
                warnings.push(format!("Failed storing {platform} ({label}): {e}"));
                keys_skipped += 1;
            }
        }
    }

    // Import models (LEFT JOIN fallback_config for priority).
    let mut models_to_upsert = Vec::new();
    let model_cols = table_columns(&conn, "models")?;
    if !model_cols.is_empty() {
        let has_fallback = !table_columns(&conn, "fallback_config")?.is_empty();
        let has_tools = model_cols.iter().any(|c| c == "supports_tools");
        let has_vision = model_cols.iter().any(|c| c == "supports_vision");
        let has_intel = model_cols.iter().any(|c| c == "intelligence_rank");
        let has_speed = model_cols.iter().any(|c| c == "speed_rank");
        let has_ctx = model_cols.iter().any(|c| c == "context_window");
        let has_display = model_cols.iter().any(|c| c == "display_name");
        let has_enabled = model_cols.iter().any(|c| c == "enabled");
        let has_source = model_cols.iter().any(|c| c == "source");
        let has_budget = model_cols.iter().any(|c| c == "monthly_token_budget");
        let has_rpm = model_cols.iter().any(|c| c == "rpm_limit");
        let has_rpd = model_cols.iter().any(|c| c == "rpd_limit");
        let has_tpm = model_cols.iter().any(|c| c == "tpm_limit");
        let has_tpd = model_cols.iter().any(|c| c == "tpd_limit");

        let join_clause = if has_fallback {
            "LEFT JOIN fallback_config fc ON fc.model_db_id = m.id"
        } else {
            ""
        };
        let prio_expr = if has_fallback {
            "COALESCE(fc.priority, 100)"
        } else {
            "100"
        };
        let sql = format!(
            "SELECT m.platform, m.model_id, {}, {}, {}, {}, {}, {}, {}, {prio_expr}, {}, {}, {}, {}, {}, {}
             FROM models m {join_clause}",
            if has_display { "COALESCE(m.display_name, m.model_id)" } else { "m.model_id" },
            if has_ctx { "m.context_window" } else { "NULL" },
            if has_vision { "COALESCE(m.supports_vision, 0)" } else { "0" },
            if has_tools { "COALESCE(m.supports_tools, 1)" } else { "1" },
            if has_intel { "COALESCE(m.intelligence_rank, 50)" } else { "50" },
            if has_speed { "COALESCE(m.speed_rank, 50)" } else { "50" },
            if has_enabled { "COALESCE(m.enabled, 1)" } else { "1" },
            if has_source { "COALESCE(m.source, 'imported')" } else { "'imported'" },
            if has_budget { "m.monthly_token_budget" } else { "NULL" },
            if has_rpm { "m.rpm_limit" } else { "NULL" },
            if has_rpd { "m.rpd_limit" } else { "NULL" },
            if has_tpm { "m.tpm_limit" } else { "NULL" },
            if has_tpd { "m.tpd_limit" } else { "NULL" },
        );

        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map([], |row| {
            let platform: String = row.get(0)?;
            let model_id: String = row.get(1)?;
            let lower = model_id.to_ascii_lowercase();
            let supports_thinking = lower.contains("think")
                || lower.contains("reason")
                || lower.contains("r1")
                || lower.contains("qwq")
                || lower.contains("o1")
                || lower.contains("o3");
            let raw_budget: Option<String> = row.get(11)?;
            let raw_rpm = row.get::<_, Option<i64>>(12)?.and_then(|n| (n > 0).then_some(n as u64));
            let raw_rpd = row.get::<_, Option<i64>>(13)?.and_then(|n| (n > 0).then_some(n as u64));
            let raw_tpm = row.get::<_, Option<i64>>(14)?.and_then(|n| (n > 0).then_some(n as u64));
            let raw_tpd = row.get::<_, Option<i64>>(15)?.and_then(|n| (n > 0).then_some(n as u64));
            let fallback_q = builtin_model_quota_metadata(&platform, &model_id);
            let monthly_token_budget = raw_budget
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .or_else(|| fallback_q.monthly_token_budget.map(ToOwned::to_owned));
            let parsed_toks = monthly_token_budget
                .as_deref()
                .map(parse_monthly_budget_tokens)
                .unwrap_or(0);
            let monthly_token_budget_tokens = if parsed_toks > 0 {
                Some(parsed_toks)
            } else {
                fallback_q.monthly_token_budget_tokens
            };
            Ok(VaultModelInput {
                platform,
                display_name: row.get(2)?,
                model_id,
                context_window: row
                    .get::<_, Option<i64>>(3)?
                    .and_then(|n| (n > 0).then_some(n as u64))
                    .or(fallback_q.context_window),
                supports_vision: row.get::<_, i64>(4)? != 0,
                supports_tools: row.get::<_, i64>(5)? != 0,
                supports_thinking,
                intelligence_rank: row.get::<_, i64>(6)? as i32,
                speed_rank: row.get::<_, i64>(7)? as i32,
                enabled: row.get::<_, i64>(8)? != 0,
                priority: row.get::<_, i64>(9)? as i32,
                source: row.get::<_, String>(10)?,
                monthly_token_budget,
                monthly_token_budget_tokens,
                rpm_limit: raw_rpm.or(fallback_q.rpm_limit),
                rpd_limit: raw_rpd.or(fallback_q.rpd_limit),
                tpm_limit: raw_tpm.or(fallback_q.tpm_limit),
                tpd_limit: raw_tpd.or(fallback_q.tpd_limit),
            })
        })?;
        for r in rows {
            match r {
                Ok(m) => models_to_upsert.push(m),
                Err(e) => warnings.push(format!("Skipped unreadable model row: {e}")),
            }
        }
    }

    let mut models_imported = if models_to_upsert.is_empty() {
        0
    } else {
        store.upsert_vault_models(&models_to_upsert)?
    };

    // Sync current UTC month usage if `model_monthly_usage` table exists in freeapi.db.
    if let Err(e) = sync_monthly_usage_from_conn(&conn, store) {
        warnings.push(format!("Skipped model_monthly_usage sync: {e}"));
    }

    // Seed starter chat models for any enabled provider key that has 0 enabled models.
    models_imported += seed_missing_provider_models(store)?;

    // Ensure at least one local app API key exists for Claude CLI / external tools.
    if store.list_app_api_keys()?.is_empty() {
        let _ = store.create_app_api_key("AetherForge Local Key")?;
    }

    Ok(ImportFreeLlmVaultResult {
        keys_imported,
        keys_skipped,
        models_imported,
        warnings,
        source_db_path,
    })
}

/// Ensures every platform with an enabled key in `vault_keys` has at least one enabled chat model
/// in `vault_models` by inserting curated starter models with built-in monthly token budgets.
pub fn seed_missing_provider_models(store: &UccStore) -> Result<usize> {
    let keys = store.list_vault_keys()?;
    let existing_models = store.list_vault_models()?;

    let mut enabled_platforms: HashSet<String> = HashSet::new();
    for k in &keys {
        if k.enabled {
            enabled_platforms.insert(k.platform.trim().to_ascii_lowercase());
        }
    }

    let mut platforms_with_enabled_model: HashSet<String> = HashSet::new();
    for m in &existing_models {
        if m.enabled {
            platforms_with_enabled_model.insert(m.platform.trim().to_ascii_lowercase());
        }
    }

    let mut to_insert = Vec::new();
    let mut sorted_platforms: Vec<String> = enabled_platforms.into_iter().collect();
    sorted_platforms.sort();
    for plat in sorted_platforms {
        if platforms_with_enabled_model.contains(&plat) {
            continue;
        }
        let starters = starter_models_for_platform(&plat);
        if !starters.is_empty() {
            to_insert.extend(starters);
        }
    }

    if to_insert.is_empty() {
        Ok(0)
    } else {
        store.upsert_vault_models(&to_insert)
    }
}

/// Backfills missing monthly token budgets and rate limits on `vault_models` (100% standalone via
/// built-in catalog quotas), optionally enriching from a read-only `freeapi.db` (zero key access!)
/// and syncing current UTC month usage rows. Returns `(models_updated, usage_rows_synced)`.
pub fn backfill_model_budgets(
    store: &UccStore,
    optional_freellm_dir: Option<&Path>,
) -> Result<(usize, usize)> {
    let mut existing = store.list_vault_models()?;
    let mut updated_map: HashMap<(String, String), VaultModelInput> = HashMap::new();

    // Step 1: Standalone built-in quota metadata fill.
    for m in &mut existing {
        let p = m.platform.trim().to_ascii_lowercase();
        let q = builtin_model_quota_metadata(&p, &m.model_id);
        let mut changed = false;

        let mut next_label = m.monthly_token_budget.clone();
        if next_label.as_deref().map(str::trim).unwrap_or("").is_empty() {
            if let Some(lbl) = q.monthly_token_budget {
                next_label = Some(lbl.to_string());
                changed = true;
            }
        }
        let mut next_tokens = m.monthly_token_budget_tokens;
        if next_tokens.unwrap_or(0) == 0 {
            let from_lbl = next_label
                .as_deref()
                .map(parse_monthly_budget_tokens)
                .unwrap_or(0);
            if from_lbl > 0 {
                next_tokens = Some(from_lbl);
                changed = true;
            } else if let Some(qt) = q.monthly_token_budget_tokens {
                next_tokens = Some(qt);
                changed = true;
            }
        }
        let next_rpm = m.rpm_limit.or(q.rpm_limit);
        let next_rpd = m.rpd_limit.or(q.rpd_limit);
        let next_tpm = m.tpm_limit.or(q.tpm_limit);
        let next_tpd = m.tpd_limit.or(q.tpd_limit);
        let next_ctx = m.context_window.or(q.context_window);
        if next_rpm != m.rpm_limit
            || next_rpd != m.rpd_limit
            || next_tpm != m.tpm_limit
            || next_tpd != m.tpd_limit
            || next_ctx != m.context_window
        {
            changed = true;
        }

        if changed {
            m.monthly_token_budget = next_label.clone();
            m.monthly_token_budget_tokens = next_tokens;
            m.rpm_limit = next_rpm;
            m.rpd_limit = next_rpd;
            m.tpm_limit = next_tpm;
            m.tpd_limit = next_tpd;
            m.context_window = next_ctx;
            updated_map.insert(
                (p.clone(), m.model_id.to_ascii_lowercase()),
                VaultModelInput {
                    platform: p,
                    model_id: m.model_id.clone(),
                    display_name: m.display_name.clone(),
                    context_window: next_ctx,
                    supports_vision: m.supports_vision,
                    supports_tools: m.supports_tools,
                    supports_thinking: m.supports_thinking,
                    intelligence_rank: m.intelligence_rank,
                    speed_rank: m.speed_rank,
                    enabled: m.enabled,
                    priority: m.priority,
                    source: m.source.clone(),
                    monthly_token_budget: next_label,
                    monthly_token_budget_tokens: next_tokens,
                    rpm_limit: next_rpm,
                    rpd_limit: next_rpd,
                    tpm_limit: next_tpm,
                    tpd_limit: next_tpd,
                },
            );
        }
    }

    // Step 2: Optional read-only enrichment from FreeLLMAPI's freeapi.db (ZERO key access!).
    let mut usage_rows_synced = 0usize;
    if let Some(dir) = optional_freellm_dir {
        let db_path = dir.join("freeapi.db");
        if db_path.exists() {
            let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
            if let Ok(conn) = Connection::open_with_flags(&db_path, flags) {
                let _ = conn.busy_timeout(Duration::from_millis(3_000));

                if let Ok(cols) = table_columns(&conn, "models") {
                    let has_budget = cols.iter().any(|c| c == "monthly_token_budget");
                    let has_rpm = cols.iter().any(|c| c == "rpm_limit");
                    let has_rpd = cols.iter().any(|c| c == "rpd_limit");
                    let has_tpm = cols.iter().any(|c| c == "tpm_limit");
                    let has_tpd = cols.iter().any(|c| c == "tpd_limit");
                    if has_budget || has_rpm || has_rpd || has_tpm || has_tpd {
                        let sql = format!(
                            "SELECT platform, model_id, {}, {}, {}, {}, {} FROM models",
                            if has_budget { "monthly_token_budget" } else { "NULL" },
                            if has_rpm { "rpm_limit" } else { "NULL" },
                            if has_rpd { "rpd_limit" } else { "NULL" },
                            if has_tpm { "tpm_limit" } else { "NULL" },
                            if has_tpd { "tpd_limit" } else { "NULL" },
                        );
                        let mut existing_by_key: HashMap<(String, String), &ucc_core::VaultModelInfo> =
                            HashMap::new();
                        for m in &existing {
                            existing_by_key.insert(
                                (m.platform.trim().to_ascii_lowercase(), m.model_id.to_ascii_lowercase()),
                                m,
                            );
                        }
                        if let Ok(mut stmt) = conn.prepare(&sql) {
                            if let Ok(rows) = stmt.query_map([], |row| {
                                Ok((
                                    row.get::<_, String>(0)?,
                                    row.get::<_, String>(1)?,
                                    row.get::<_, Option<String>>(2)?,
                                    row.get::<_, Option<i64>>(3)?.and_then(|n| (n > 0).then_some(n as u64)),
                                    row.get::<_, Option<i64>>(4)?.and_then(|n| (n > 0).then_some(n as u64)),
                                    row.get::<_, Option<i64>>(5)?.and_then(|n| (n > 0).then_some(n as u64)),
                                    row.get::<_, Option<i64>>(6)?.and_then(|n| (n > 0).then_some(n as u64)),
                                ))
                            }) {
                                for r in rows.flatten() {
                                    let (plat, mid, lbl_opt, rpm, rpd, tpm, tpd) = r;
                                    let key = (plat.trim().to_ascii_lowercase(), mid.to_ascii_lowercase());
                                    let Some(cur) = existing_by_key.get(&key) else {
                                        continue;
                                    };
                                    let lbl = lbl_opt
                                        .map(|s| s.trim().to_string())
                                        .filter(|s| !s.is_empty());
                                    let parsed = lbl.as_deref().map(parse_monthly_budget_tokens).unwrap_or(0);
                                    let toks = (parsed > 0).then_some(parsed);
                                    if lbl.is_some() || toks.is_some() || rpm.is_some() || rpd.is_some() || tpm.is_some() || tpd.is_some() {
                                        let entry = updated_map.entry(key.clone()).or_insert_with(|| VaultModelInput {
                                            platform: key.0.clone(),
                                            model_id: cur.model_id.clone(),
                                            display_name: cur.display_name.clone(),
                                            context_window: cur.context_window,
                                            supports_vision: cur.supports_vision,
                                            supports_tools: cur.supports_tools,
                                            supports_thinking: cur.supports_thinking,
                                            intelligence_rank: cur.intelligence_rank,
                                            speed_rank: cur.speed_rank,
                                            enabled: cur.enabled,
                                            priority: cur.priority,
                                            source: cur.source.clone(),
                                            monthly_token_budget: cur.monthly_token_budget.clone(),
                                            monthly_token_budget_tokens: cur.monthly_token_budget_tokens,
                                            rpm_limit: cur.rpm_limit,
                                            rpd_limit: cur.rpd_limit,
                                            tpm_limit: cur.tpm_limit,
                                            tpd_limit: cur.tpd_limit,
                                        });
                                        if let Some(l) = lbl {
                                            entry.monthly_token_budget = Some(l);
                                        }
                                        if let Some(t) = toks {
                                            entry.monthly_token_budget_tokens = Some(t);
                                        }
                                        if rpm.is_some() {
                                            entry.rpm_limit = rpm;
                                        }
                                        if rpd.is_some() {
                                            entry.rpd_limit = rpd;
                                        }
                                        if tpm.is_some() {
                                            entry.tpm_limit = tpm;
                                        }
                                        if tpd.is_some() {
                                            entry.tpd_limit = tpd;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                if let Ok(n) = sync_monthly_usage_from_conn(&conn, store) {
                    usage_rows_synced = n;
                }
            }
        }
    }

    let mut models_updated = if updated_map.is_empty() {
        0
    } else {
        let batch: Vec<VaultModelInput> = updated_map.into_values().collect();
        store.upsert_vault_models(&batch)?
    };

    models_updated += seed_missing_provider_models(store)?;

    Ok((models_updated, usage_rows_synced))
}

fn sync_monthly_usage_from_conn(conn: &Connection, store: &UccStore) -> Result<usize> {
    if table_columns(conn, "model_monthly_usage")?.is_empty() {
        return Ok(0);
    }
    let month = store.current_utc_month()?;
    let mut stmt = conn.prepare(
        "SELECT platform, model_id, tokens FROM model_monthly_usage WHERE month = ?1",
    )?;
    let rows = stmt.query_map(rusqlite::params![month], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, i64>(2)?.max(0) as u64,
        ))
    })?;
    let mut synced = 0usize;
    for r in rows.flatten() {
        let (platform, model_id, tokens) = r;
        if tokens > 0 {
            store.set_model_monthly_usage_if_higher(&platform, &model_id, &month, tokens)?;
            synced += 1;
        }
    }
    Ok(synced)
}

/// Seeds out-of-box keyless providers/models and a default local App API key on a fresh
/// AetherForge database so the built-in engine works immediately with zero external apps.
pub fn seed_builtin_defaults(store: &UccStore) -> Result<usize> {
    let mut seeded = 0usize;

    if store.list_app_api_keys()?.is_empty() {
        let _ = store.create_app_api_key("AetherForge Local Key")?;
        seeded += 1;
    }

    if store.list_vault_keys()?.is_empty() {
        for (platform, label, priority) in [
            ("ovh", "OVH AI Endpoints (Keyless)", 10),
            ("kilo", "Kilo Gateway (Keyless)", 20),
        ] {
            let saved = store.upsert_vault_key(UpsertVaultKeyRequest {
                id: None,
                platform: platform.to_string(),
                label: Some(label.to_string()),
                api_key: None,
                base_url: None,
                enabled: Some(true),
                priority: Some(priority),
            })?;
            let _ = store.update_vault_key_status(&saved.id, "ready", None);
            seeded += 1;
        }
    }

    seeded += seed_missing_provider_models(store)?;

    Ok(seeded)
}

fn table_columns(conn: &Connection, table: &str) -> Result<Vec<String>> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let cols = stmt.query_map([], |row| row.get::<_, String>(1))?;
    let mut out = Vec::new();
    for c in cols {
        out.push(c?);
    }
    Ok(out)
}

/// Probes a provider endpoint to verify a vault key's health, measure latency,
/// and discover available model IDs when supported.
pub async fn test_vault_key(
    http: &reqwest::Client,
    key: &VaultKeyInfo,
    raw_secret: &str,
    store: Option<&UccStore>,
) -> Result<TestVaultKeyResult> {
    let platform = key.platform.trim().to_ascii_lowercase();
    let base = effective_base_url(&platform, key.base_url.as_deref());
    let start = Instant::now();

    let (healthy, message, discovered_models) = match platform.as_str() {
        "google" => {
            let root = base.unwrap_or_else(|| "https://generativelanguage.googleapis.com".to_string());
            let url = format!("{root}/v1beta/models");
            probe_get(http, &url, &[("x-goog-api-key", raw_secret)], Some(parse_gemini_models)).await
        }
        "anthropic" | "custom_anthropic" => {
            let root = base.unwrap_or_else(|| "https://api.anthropic.com".to_string());
            let root_no_v1 = crate::discovery::normalize_anthropic_base_url(&root);
            let url = format!("{root_no_v1}/v1/models");
            probe_get(
                http,
                &url,
                &[("x-api-key", raw_secret), ("anthropic-version", "2023-06-01")],
                Some(parse_openai_models),
            )
            .await
        }
        "cloudflare" => {
            if let Some((acct, tok)) = split_cloudflare_credential(raw_secret) {
                let url = format!(
                    "https://api.cloudflare.com/client/v4/accounts/{acct}/ai/models/search?per_page=10"
                );
                let auth = format!("Bearer {tok}");
                probe_get(http, &url, &[("Authorization", &auth)], None).await
            } else {
                (
                    false,
                    "Expected Cloudflare credential format `account_id:api_token`".to_string(),
                    None,
                )
            }
        }
        "tavily" => {
            let resp = http
                .post("https://api.tavily.com/search")
                .header(CONTENT_TYPE, "application/json")
                .timeout(Duration::from_secs(10))
                .json(&json!({ "api_key": raw_secret, "query": "ping", "max_results": 1 }))
                .send()
                .await;
            interpret_simple_response(resp, "Tavily").await
        }
        "exa" => {
            let resp = http
                .post("https://api.exa.ai/search")
                .header("x-api-key", raw_secret)
                .header(CONTENT_TYPE, "application/json")
                .timeout(Duration::from_secs(10))
                .json(&json!({ "query": "ping", "numResults": 1 }))
                .send()
                .await;
            interpret_simple_response(resp, "Exa").await
        }
        "brave" => {
            let resp = http
                .get("https://api.search.brave.com/res/v1/web/search?q=ping&count=1")
                .header("X-Subscription-Token", raw_secret)
                .timeout(Duration::from_secs(10))
                .send()
                .await;
            interpret_simple_response(resp, "Brave Search").await
        }
        "firecrawl" => {
            let auth = format!("Bearer {raw_secret}");
            let resp = http
                .get("https://api.firecrawl.dev/v1/team/credit-usage")
                .header(AUTHORIZATION, auth)
                .timeout(Duration::from_secs(10))
                .send()
                .await;
            interpret_simple_response(resp, "Firecrawl").await
        }
        "aihorde" => {
            let apikey = if raw_secret.trim().is_empty() { "0000000000" } else { raw_secret.trim() };
            probe_get(
                http,
                "https://aihorde.net/api/v2/status/models?type=text",
                &[("apikey", apikey)],
                None,
            )
            .await
        }
        _ => {
            if let Some(root) = base {
                let root = root.trim_end_matches('/');
                let url = if root.ends_with("/v1") || root.contains("/api/gateway/") {
                    format!("{root}/models")
                } else {
                    format!("{root}/v1/models")
                };
                let auth_owned = format!("Bearer {}", raw_secret.trim());
                let hdrs: Vec<(&str, &str)> = if raw_secret.trim().is_empty() {
                    Vec::new()
                } else {
                    vec![("Authorization", &auth_owned)]
                };
                probe_get(http, &url, &hdrs, Some(parse_openai_models)).await
            } else {
                (false, format!("No endpoint URL configured for platform '{platform}'"), None)
            }
        }
    };

    let latency_ms = start.elapsed().as_millis() as u64;
    if let Some(st) = store {
        let status_str = if healthy { "healthy" } else { "error" };
        let err_opt = if healthy { None } else { Some(message.as_str()) };
        let _ = st.update_vault_key_status(&key.id, status_str, err_opt);
    }

    Ok(TestVaultKeyResult {
        id: key.id.clone(),
        platform: key.platform.clone(),
        healthy,
        latency_ms: Some(latency_ms),
        message,
        discovered_models,
    })
}

async fn probe_get(
    http: &reqwest::Client,
    url: &str,
    headers: &[(&str, &str)],
    model_parser: Option<fn(&Value) -> Vec<String>>,
) -> (bool, String, Option<Vec<String>>) {
    let mut req = http.get(url).timeout(Duration::from_secs(12));
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    let resp = match req.send().await {
        Ok(r) => r,
        Err(e) => return (false, format!("Request failed: {e}"), None),
    };
    let status = resp.status();
    let code = status.as_u16();
    let body = resp.text().await.unwrap_or_default();
    if status.is_success() {
        let models = model_parser.and_then(|parse| {
            serde_json::from_str::<Value>(&body)
                .ok()
                .map(|v| parse(&v))
                .filter(|m| !m.is_empty())
        });
        let msg = match &models {
            Some(m) => format!("HTTP {code} OK ({} models discovered)", m.len()),
            None => format!("HTTP {code} OK"),
        };
        (true, msg, models)
    } else {
        let (_, msg) = crate::discovery::parse_api_error_body(&body, code);
        (false, msg, None)
    }
}

async fn interpret_simple_response(
    resp: std::result::Result<reqwest::Response, reqwest::Error>,
    label: &str,
) -> (bool, String, Option<Vec<String>>) {
    match resp {
        Ok(r) if r.status().is_success() => (true, format!("{label} HTTP {} OK", r.status().as_u16()), None),
        Ok(r) => {
            let code = r.status().as_u16();
            let body = r.text().await.unwrap_or_default();
            let (_, msg) = crate::discovery::parse_api_error_body(&body, code);
            (false, format!("{label}: {msg}"), None)
        }
        Err(e) => (false, format!("{label} probe failed: {e}"), None),
    }
}

fn parse_openai_models(val: &Value) -> Vec<String> {
    val.get("data")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|item| item.get("id").and_then(|v| v.as_str()).map(ToOwned::to_owned))
                .take(200)
                .collect()
        })
        .unwrap_or_default()
}

fn parse_gemini_models(val: &Value) -> Vec<String> {
    val.get("models")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    item.get("name")
                        .and_then(|v| v.as_str())
                        .map(|s| s.strip_prefix("models/").unwrap_or(s).to_string())
                })
                .take(200)
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ucc_core::encrypt_secret_hex;

    #[test]
    fn imports_node_style_16_byte_iv_freellmapi_db() {
        let dir = std::env::temp_dir().join(format!("af-import-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();

        let source_key_hex = "0102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f20";
        let source_key = parse_hex_key(source_key_hex).unwrap();
        std::fs::write(dir.join(".encryption-key"), source_key_hex).unwrap();

        let (enc, iv, tag) = encrypt_secret_hex(&source_key, "gsk_test_groq_secret_12345").unwrap();
        assert_eq!(iv.len(), 32); // 16-byte IV

        let db_path = dir.join("freeapi.db");
        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE api_keys (id INTEGER PRIMARY KEY, platform TEXT, label TEXT, encrypted_key TEXT, iv TEXT, auth_tag TEXT, base_url TEXT, enabled INTEGER, status TEXT, last_health_error TEXT);
             CREATE TABLE models (id INTEGER PRIMARY KEY, platform TEXT, model_id TEXT, display_name TEXT, context_window INTEGER, supports_vision INTEGER, supports_tools INTEGER, intelligence_rank INTEGER, speed_rank INTEGER, enabled INTEGER, source TEXT);
             CREATE TABLE fallback_config (id INTEGER PRIMARY KEY, model_db_id INTEGER, priority INTEGER);",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO api_keys (platform, label, encrypted_key, iv, auth_tag, base_url, enabled, status, last_health_error) VALUES ('groq', 'primary', ?1, ?2, ?3, NULL, 1, 'healthy', NULL)",
            rusqlite::params![enc, iv, tag],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO api_keys (platform, label, encrypted_key, iv, auth_tag, base_url, enabled, status, last_health_error) VALUES ('kilo', 'anon', '', '', '', NULL, 1, 'healthy', NULL)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO models (id, platform, model_id, display_name, context_window, supports_vision, supports_tools, intelligence_rank, speed_rank, enabled, source) VALUES (1, 'groq', 'llama-3.3-70b-versatile', 'Llama 3.3 70B', 131072, 0, 1, 10, 5, 1, 'catalog')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO fallback_config (model_db_id, priority) VALUES (1, 1)",
            [],
        )
        .unwrap();
        drop(conn);

        let store = UccStore::open_in_memory().unwrap();
        let res1 = import_freellmapi_vault(&store, &dir).unwrap();
        assert_eq!(res1.keys_imported, 2);
        assert_eq!(res1.keys_skipped, 0);
        // 1 imported groq model + 2 starter kilo models seeded because kilo key had 0 models.
        assert_eq!(res1.models_imported, 3);

        // Idempotent second import does not duplicate keys or re-seed kilo starter models.
        let res2 = import_freellmapi_vault(&store, &dir).unwrap();
        assert_eq!(res2.keys_imported, 2);
        assert_eq!(res2.models_imported, 1);
        assert_eq!(store.list_vault_keys().unwrap().len(), 2);

        let groq_key = store
            .list_vault_keys()
            .unwrap()
            .into_iter()
            .find(|k| k.platform == "groq")
            .unwrap();
        assert_eq!(
            store.reveal_vault_key(&groq_key.id).unwrap(),
            "gsk_test_groq_secret_12345"
        );
        assert!(!store.list_app_api_keys().unwrap().is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn seeds_missing_provider_models_and_backfills_budgets_and_usage() {
        let store = UccStore::open_in_memory().unwrap();
        store
            .upsert_vault_key(UpsertVaultKeyRequest {
                id: None,
                platform: "huggingface".into(),
                label: Some("hf-main".into()),
                api_key: Some("hf_test_token".into()),
                base_url: None,
                enabled: Some(true),
                priority: Some(5),
            })
            .unwrap();
        // Also insert a groq model with missing budget metadata.
        store
            .upsert_vault_models(&[VaultModelInput {
                platform: "groq".into(),
                model_id: "llama-3.3-70b-versatile".into(),
                display_name: "Llama 3.3 70B".into(),
                enabled: true,
                priority: 1,
                source: "imported".into(),
                ..Default::default()
            }])
            .unwrap();

        let (models_updated, usage_synced) = backfill_model_budgets(&store, None).unwrap();
        assert!(models_updated >= 4); // 1 groq backfilled + 3 hf starters
        assert_eq!(usage_synced, 0);

        let models = store.list_vault_models().unwrap();
        let hf_models: Vec<_> = models.iter().filter(|m| m.platform == "huggingface").collect();
        assert!(!hf_models.is_empty());
        assert_eq!(hf_models[0].monthly_token_budget.as_deref(), Some("~1-3M"));
        assert_eq!(hf_models[0].monthly_token_budget_tokens, Some(3_000_000));

        let groq_model = models
            .iter()
            .find(|m| m.platform == "groq" && m.model_id == "llama-3.3-70b-versatile")
            .unwrap();
        assert_eq!(groq_model.monthly_token_budget.as_deref(), Some("~15M"));
        assert_eq!(groq_model.tpd_limit, Some(500_000));

        // Optional read-only freeapi.db enrichment (no .encryption-key needed!).
        let dir = std::env::temp_dir().join(format!("af-budget-sync-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let month = store.current_utc_month().unwrap();
        let conn = Connection::open(dir.join("freeapi.db")).unwrap();
        conn.execute_batch(
            "CREATE TABLE models (platform TEXT, model_id TEXT, monthly_token_budget TEXT, rpm_limit INTEGER, rpd_limit INTEGER, tpm_limit INTEGER, tpd_limit INTEGER);
             CREATE TABLE model_monthly_usage (platform TEXT, model_id TEXT, month TEXT, tokens INTEGER);",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO models VALUES ('groq', 'llama-3.3-70b-versatile', '~20M', 30, 1000, NULL, 500000)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO model_monthly_usage VALUES ('groq', 'llama-3.3-70b-versatile', ?1, 123456)",
            rusqlite::params![month],
        )
        .unwrap();
        drop(conn);

        let (_m_upd, u_synced) = backfill_model_budgets(&store, Some(&dir)).unwrap();
        assert_eq!(u_synced, 1);
        let usage = store.list_model_monthly_usage(Some(&month)).unwrap();
        assert_eq!(usage.len(), 1);
        assert_eq!(usage[0].2, 123_456);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
