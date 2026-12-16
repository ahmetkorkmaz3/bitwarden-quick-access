use uuid::Uuid;

/// Official open-source Bitwarden client id used for login requests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClientId {
    #[default]
    Cli,
    Desktop,
}

impl ClientId {
    pub fn as_str(&self) -> &'static str {
        match self {
            ClientId::Cli => "cli",
            ClientId::Desktop => "desktop",
        }
    }
}

/// The device identity QuickVault presents to the server. The name is always "QuickVault".
#[derive(Debug, Clone)]
pub struct DeviceIdentity {
    pub id: Uuid,
    pub name: String,
    pub device_type: u8,
    pub client_id: ClientId,
}

impl DeviceIdentity {
    pub fn new_random(client_id: ClientId) -> DeviceIdentity {
        DeviceIdentity::with_id(Uuid::new_v4(), client_id)
    }

    /// The identity of a known device id (for example the one stored in an account header).
    pub fn with_id(id: Uuid, client_id: ClientId) -> DeviceIdentity {
        let device_type = match client_id {
            ClientId::Cli => 24,    // MacOsCLI
            ClientId::Desktop => 7, // MacOsDesktop
        };
        DeviceIdentity {
            id,
            name: "QuickVault".to_string(),
            device_type,
            client_id,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_name_is_quickvault() {
        let d = DeviceIdentity::new_random(ClientId::Cli);
        assert_eq!(d.name, "QuickVault");
        assert_eq!(d.device_type, 24);
        let d = DeviceIdentity::new_random(ClientId::Desktop);
        assert_eq!(d.device_type, 7);
        assert_eq!(d.client_id.as_str(), "desktop");
        assert_eq!(ClientId::default().as_str(), "cli");
    }

    #[test]
    fn device_ids_are_random() {
        let a = DeviceIdentity::new_random(ClientId::Cli);
        let b = DeviceIdentity::new_random(ClientId::Cli);
        assert_ne!(a.id, b.id);
        let id = Uuid::new_v4();
        let c = DeviceIdentity::with_id(id, ClientId::Desktop);
        assert_eq!(
            (c.id, c.device_type, c.name.as_str()),
            (id, 7, "QuickVault")
        );
    }
}
