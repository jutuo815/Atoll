// Kiro：本机 kiro-cli 凭证直查官方 usage limits。

use serde_json::Value;

use super::*;

pub(crate) fn kiro_row() -> Value {
    let home = local::home_dir();
    let appdata = local::appdata_dir();
    let localappdata = local::localappdata_dir();
    if let Some(creds) = local::kiro_local_creds(appdata.as_deref(), localappdata.as_deref(), &home) {
        if let Some(r) = remote::kiro_usage_limits_row(&creds.access_token, creds.profile_arn.as_deref()) {
            return fill_app(r, "Kiro");
        }
    }
    none_row("Kiro", "需登录 kiro-cli 以读取套餐与赠送积分")
}