//! The device identity file: the device id QuickVault presents to the server, kept across
//! runs so the server does not see a new device (and ask for a new-device code) each time.

use std::path::Path;

use uuid::Uuid;

use super::files::{ensure_dir, write_atomic};
use crate::device::{ClientId, DeviceIdentity};
use crate::{Error, Result};

/// The file name under the store root.
pub const DEVICE_FILE: &str = "device.json";

/// Loads `<root>/device.json` or creates it. See [`load_or_create_device_at`].
pub fn load_or_create_device(root: &Path, client: ClientId) -> Result<DeviceIdentity> {
    load_or_create_device_at(&root.join(DEVICE_FILE), client)
}

/// Loads the stored device id at `path` or creates a new one. The stored id is kept when
/// `client` changes; the file then names the new client. A missing or unreadable file
/// gets a new random id. The file holds only `id` and `client_id` and is written again
/// each time (atomically, mode 0600, so a looser mode is fixed). The folder is created
/// with mode 0700 if it is missing.
pub fn load_or_create_device_at(path: &Path, client: ClientId) -> Result<DeviceIdentity> {
    let stored_id = std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v["id"].as_str().and_then(|s| Uuid::parse_str(s).ok()));
    let device = match stored_id {
        Some(id) => DeviceIdentity::with_id(id, client),
        None => DeviceIdentity::new_random(client),
    };
    let dir = path.parent().ok_or(Error::Storage("invalid file path"))?;
    ensure_dir(dir)?;
    let body = serde_json::json!({
        "id": device.id.to_string(),
        "client_id": client.as_str(),
    });
    write_atomic(path, body.to_string().as_bytes())?;
    Ok(device)
}
