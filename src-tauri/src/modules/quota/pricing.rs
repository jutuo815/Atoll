// 2026 主流编码 Agent 模型离线单价表（美元 / 1M tokens）
//
// 仅在本地日志未直接提供 `costUSD` / `cost` 时用于合理估算，
// 优先匹配更具体的型号前缀，包含 Prompt Cache 读取与写入单价。

/// 返回 `(input, output, cache_read, cache_write)` 美元 / 1M tokens。
pub fn prices_per_million(model: &str) -> (f64, f64, f64, f64) {
    let m = model.to_ascii_lowercase();

    // Anthropic Claude 系列
    if m.contains("opus-4-5") || m.contains("opus-4.5") || m.contains("opus-4-6") || m.contains("opus-4.6") {
        return (5.0, 25.0, 0.5, 6.25);
    }
    if m.contains("opus") {
        return (15.0, 75.0, 1.5, 18.75);
    }
    if m.contains("haiku-4") || m.contains("haiku-3-5") || m.contains("haiku-3.5") {
        return (0.8, 4.0, 0.08, 1.0);
    }
    if m.contains("haiku") {
        return (0.25, 1.25, 0.03, 0.30);
    }
    if m.contains("sonnet") || m.contains("claude") {
        return (3.0, 15.0, 0.3, 3.75);
    }

    // OpenAI / Codex 系列
    if m.contains("gpt-5-mini") || m.contains("o4-mini") || m.contains("o3-mini") {
        return (0.25, 2.0, 0.025, 0.25);
    }
    if m.contains("gpt-5") || m.contains("codex") || m.contains("o3") {
        return (1.25, 10.0, 0.125, 1.25);
    }
    if m.contains("gpt-4o-mini") || m.contains("gpt-4.1-mini") || m.contains("-mini") {
        return (0.15, 0.6, 0.075, 0.15);
    }
    if m.contains("gpt-4.1") || m.contains("gpt-4o") || m.contains("gpt-4") {
        return (2.0, 8.0, 0.5, 2.0);
    }

    // Google Gemini 系列
    if m.contains("gemini") && m.contains("flash-lite") {
        return (0.075, 0.3, 0.018, 0.075);
    }
    if m.contains("gemini") && m.contains("flash") {
        return (0.3, 2.5, 0.075, 0.3);
    }
    if m.contains("gemini") {
        return (1.25, 10.0, 0.31, 1.25);
    }

    // 国产主流编码模型（DeepSeek / Kimi / GLM / Qwen / MiniMax）
    if m.contains("deepseek-r1") || m.contains("reasoner") {
        return (0.55, 2.19, 0.14, 0.55);
    }
    if m.contains("deepseek") {
        return (0.27, 1.10, 0.07, 0.27);
    }
    if m.contains("kimi") || m.contains("moonshot") {
        return (0.60, 2.50, 0.15, 0.60);
    }
    if m.contains("glm") || m.contains("zhipu") {
        return (0.50, 2.00, 0.125, 0.50);
    }
    if m.contains("qwen") {
        return (0.40, 1.60, 0.10, 0.40);
    }
    if m.contains("minimax") {
        return (0.30, 1.20, 0.075, 0.30);
    }

    // 默认按中等主力编码模型估算
    (3.0, 15.0, 0.3, 3.75)
}

pub fn estimate_cost_usd(
    model: &str,
    input: u64,
    output: u64,
    cache_read: u64,
    cache_write: u64,
) -> f64 {
    let (pi, po, pcr, pcw) = prices_per_million(model);
    (input as f64 * pi
        + output as f64 * po
        + cache_read as f64 * pcr
        + cache_write as f64 * pcw)
        / 1_000_000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pricing_distinguishes_major_families() {
        let c_sonnet = estimate_cost_usd("claude-sonnet-4-5", 1_000_000, 0, 0, 0);
        let c_opus46 = estimate_cost_usd("claude-opus-4-6", 1_000_000, 0, 0, 0);
        let c_ds = estimate_cost_usd("deepseek-chat", 1_000_000, 0, 0, 0);
        let c_flash = estimate_cost_usd("gemini-2.5-flash", 1_000_000, 0, 0, 0);
        assert!((c_sonnet - 3.0).abs() < 1e-6);
        assert!((c_opus46 - 5.0).abs() < 1e-6);
        assert!((c_ds - 0.27).abs() < 1e-6);
        assert!((c_flash - 0.3).abs() < 1e-6);
    }
}
