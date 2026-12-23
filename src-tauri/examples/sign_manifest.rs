// 更新清单签名工具（开发 / 发布用，不进 release 二进制）
//
// 用法：
//   cargo run --example sign_manifest -- --keygen
//       生成一对 Ed25519 密钥，打印公钥（构建期经 ATOLL_RELEASE_PUBLIC_KEY 内嵌）
//       与私钥（base64，离线妥善保管，绝不进仓库）。
//   cargo run --example sign_manifest -- manifest.json
//       先按客户端相同规则规范化（normalize_manifest），再对规范化载荷签名，
//       写回规范化后的清单与 `signature` 字段，并用对应公钥自验。
//
// 私钥来源：环境变量 `ATOLL_SIGNING_KEY`（base64，32 字节）。
//   · --keygen 未设置时现场生成；
//   · 给正式清单签名时必须显式设置 ATOLL_SIGNING_KEY，绝不静默随机生成一把不匹配的钥匙。

#[allow(dead_code)]
#[path = "../src/engine/update.rs"]
mod update;

use base64::Engine as _;
use ed25519_dalek::SigningKey;
use rand_core::{OsRng, RngCore};

fn load_signing_key(allow_generate: bool) -> Result<SigningKey, String> {
    if let Ok(b64) = std::env::var("ATOLL_SIGNING_KEY") {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(b64.trim())
            .map_err(|e| format!("ATOLL_SIGNING_KEY 不是合法 base64：{e}"))?;
        let arr: [u8; 32] = bytes
            .try_into()
            .map_err(|_| "ATOLL_SIGNING_KEY 必须是 32 字节".to_string())?;
        return Ok(SigningKey::from_bytes(&arr));
    }
    if !allow_generate {
        return Err(
            "未设置环境变量 ATOLL_SIGNING_KEY：正式清单签名拒绝使用临时随机私钥（会导致客户端验签失败）。\
             如需生成新密钥请运行 sign_manifest --keygen。"
                .into(),
        );
    }
    let mut secret = [0u8; 32];
    OsRng.fill_bytes(&mut secret);
    Ok(SigningKey::from_bytes(&secret))
}

fn main() {
    if let Err(e) = run() {
        eprintln!("sign_manifest 失败：{e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let is_keygen = args.first().map(|s| s == "--keygen").unwrap_or(false);
    let secret = load_signing_key(is_keygen)?;
    let vk = secret.verifying_key();
    println!(
        "发布公钥(base64)：{}",
        base64::engine::general_purpose::STANDARD.encode(vk.to_bytes())
    );

    if is_keygen {
        println!(
            "私钥(base64, 离线妥善保管，绝不进仓库)：{}",
            base64::engine::general_purpose::STANDARD.encode(secret.to_bytes())
        );
        return Ok(());
    }

    let path = args
        .first()
        .ok_or_else(|| "用法：sign_manifest [--keygen] <manifest.json>".to_string())?;
    let text = std::fs::read_to_string(path).map_err(|e| format!("读取清单失败：{e}"))?;
    let mut manifest: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("清单不是合法 JSON：{e}"))?;

    update::sign_manifest_with_key(&mut manifest, &secret)?;

    std::fs::write(
        path,
        serde_json::to_string_pretty(&manifest).map_err(|e| format!("序列化清单失败：{e}"))?,
    )
    .map_err(|e| format!("写回清单失败：{e}"))?;
    println!("已规范化并写入签名（验签自测通过）：{path}");
    Ok(())
}
