// Kiro：只读 kiro-cli data.sqlite3（OAuth 令牌 + profile ARN）。

use super::*;

// ── Kiro：只读 kiro-cli data.sqlite3 ───────────────────────────────────────

#[derive(Clone, Debug)]
pub struct KiroCreds {
    pub access_token: String,
    pub profile_arn: Option<String>,
}

pub fn kiro_local_creds(appdata: Option<&Path>, localappdata: Option<&Path>, home: &Path) -> Option<KiroCreds> {
    let mut candidates = Vec::new();
    if let Some(a) = appdata {
        candidates.push(a.join("kiro-cli/data.sqlite3"));
        candidates.push(a.join("Kiro/data.sqlite3"));
    }
    if let Some(la) = localappdata {
        candidates.push(la.join("kiro-cli/data.sqlite3"));
    }
    candidates.push(home.join(".local/share/kiro-cli/data.sqlite3"));
    candidates.push(home.join(".kiro/data.sqlite3"));

    for db in candidates {
        if !db.is_file() {
            continue;
        }
        let raw_tok = read_sqlite_kv(&db, "auth_kv", "key", "value", "kirocli:odic:token")
            .or_else(|| read_sqlite_kv(&db, "auth_kv", "key", "value", "kirocli:social:token"));
        let Some(raw_tok) = raw_tok else { continue };
        let token = serde_json::from_str::<Value>(&raw_tok)
            .ok()
            .and_then(|v| {
                v.get("access_token")
                    .or_else(|| v.get("accessToken"))
                    .and_then(|x| x.as_str())
                    .map(|s| s.to_string())
            })
            .filter(|s| !s.is_empty());
        let Some(access_token) = token else { continue };

        let profile_arn = read_sqlite_kv(&db, "state", "key", "value", "api.codewhisperer.profile")
            .and_then(|raw_p| serde_json::from_str::<Value>(&raw_p).ok())
            .and_then(|v| v.get("arn").and_then(|x| x.as_str()).map(|s| s.to_string()))
            .filter(|s| !s.is_empty());

        return Some(KiroCreds {
            access_token,
            profile_arn,
        });
    }
    None
}
