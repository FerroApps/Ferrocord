//! Calls behind the tabs of Edit Channel: permission overwrites. Bodies are
//! built by the pure helpers at the bottom (unit-tested).

use serde_json::{Value, json};

use super::{Method, RestClient};
use crate::error::Result;
use crate::net::model::*;

impl RestClient {
    /// `PUT /channels/{c}/permissions/{id}` — creates or replaces one
    /// overwrite.
    pub async fn put_overwrite(&self, channel: ChannelId, o: &PermissionOverwrite) -> Result<()> {
        self.request(
            Method::PUT,
            &format!("/channels/{channel}/permissions/{}", o.id),
            Some(overwrite_body(o)),
        )
        .await
        .map(|_| ())
    }

    /// `DELETE /channels/{c}/permissions/{id}`.
    pub async fn delete_overwrite(&self, channel: ChannelId, id: Snowflake) -> Result<()> {
        self.request(
            Method::DELETE,
            &format!("/channels/{channel}/permissions/{id}"),
            None,
        )
        .await
        .map(|_| ())
    }

    /// `PATCH /channels/{c}` — replaces every overwrite at once ("sync with
    /// category").
    pub async fn set_overwrites(
        &self,
        channel: ChannelId,
        list: &[PermissionOverwrite],
    ) -> Result<()> {
        self.request(
            Method::PATCH,
            &format!("/channels/{channel}"),
            Some(overwrites_body(list)),
        )
        .await
        .map(|_| ())
    }
}

/// One overwrite as sent: `type` 0 = role, 1 = member, bits as strings.
pub fn overwrite_body(o: &PermissionOverwrite) -> Value {
    json!({
        "id": o.id.to_string(),
        "type": u8::from(o.member),
        "allow": o.allow.to_string(),
        "deny": o.deny.to_string(),
    })
}

pub fn overwrites_body(list: &[PermissionOverwrite]) -> Value {
    json!({ "permission_overwrites": list.iter().map(overwrite_body).collect::<Vec<_>>() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overwrite_bodies() {
        let o = PermissionOverwrite {
            id: Snowflake(5),
            member: true,
            allow: 1 << 10,
            deny: 1 << 40,
        };
        let one = json!({"id": "5", "type": 1, "allow": "1024", "deny": "1099511627776"});
        assert_eq!(overwrite_body(&o), one);
        assert_eq!(
            overwrites_body(&[o]),
            json!({ "permission_overwrites": [one] })
        );
        assert_eq!(overwrites_body(&[]), json!({ "permission_overwrites": [] }));
    }
}
