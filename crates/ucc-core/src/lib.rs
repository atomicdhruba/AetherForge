//! Core domain types, errors, SQLite persistence, permission policy,
//! hooks configuration, and settings for AetherForge.

pub mod error;
pub mod hooks;
pub mod permissions;
pub mod settings;
pub mod store;
pub mod types;
pub mod vault;

pub use error::{ErrorPayload, Result, UccError};
pub use hooks::{load_hooks_config, validate_hooks_config, DEFAULT_HOOK_TIMEOUT_MS};
pub use permissions::{classify_tool_risk, evaluate_permission, glob_match};
pub use settings::{
    default_app_data_dir, default_app_settings, default_freellmapi_data_dir,
    legacy_app_data_dir, migrate_legacy_app_data_dir,
};
pub use store::UccStore;
pub use types::*;
pub use vault::{
    decrypt_secret_hex, encrypt_secret_hex, encryption_key_path, generate_master_key,
    load_or_create_master_key, mask_secret, parse_hex_key,
};
