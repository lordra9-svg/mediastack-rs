use serde::Deserialize;

use crate::services::registry::ServiceInput;

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ServiceResourceInput {
    pub id: Option<i64>,
    pub version: Option<i64>,
    pub name: Option<String>,
    pub kind: Option<String>,
    pub base_url: Option<String>,
    pub api_key: Option<String>,
    pub enable: Option<bool>,
    pub priority: Option<i32>,
}

impl ServiceResourceInput {
    pub fn into_input(self) -> ServiceInput {
        ServiceInput {
            id: self.id,
            version: self.version,
            name: self.name,
            kind: self.kind,
            base_url: self.base_url,
            api_key: self.api_key,
            enable: self.enable,
            priority: self.priority,
        }
    }
}
