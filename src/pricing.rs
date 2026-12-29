/// Model pricing lookup (USD per 1,000,000 tokens: input_per_1m, output_per_1m).
pub fn model_pricing_per_1m(model: &str) -> (f64, f64) {
    let m = model.to_ascii_lowercase();
    if m.contains("gpt-4o-mini") || m.contains("gpt-4.1-mini") {
        (0.15, 0.60)
    } else if m.contains("gpt-4.1-nano") {
        (0.10, 0.40)
    } else if m.contains("gpt-4o") || m.contains("gpt-4.1") {
        (2.50, 10.00)
    } else if m.contains("o3-mini") || m.contains("o4-mini") {
        (1.10, 4.40)
    } else if m.contains("claude-3-5-haiku") || m.contains("claude-3.5-haiku") || m.contains("haiku") {
        (0.80, 4.00)
    } else if m.contains("claude") && m.contains("opus") {
        (15.00, 75.00)
    } else if m.contains("claude") {
        (3.00, 15.00)
    } else if m.contains("gemini") && m.contains("flash-lite") {
        (0.075, 0.30)
    } else if m.contains("gemini") && m.contains("flash") {
        (0.15, 0.60)
    } else if m.contains("gemini") && m.contains("pro") {
        (1.25, 10.00)
    } else if m.contains("deepseek-chat") || m.contains("deepseek-v3") {
        (0.27, 1.10)
    } else if m.contains("deepseek-reasoner") || m.contains("deepseek-r1") {
        (0.55, 2.19)
    } else if m.contains("llama") || m.contains("qwen") || m.contains("mistral") || m.contains("ollama") {
        (0.0, 0.0) // Local / self-hosted default
    } else {
        (0.50, 1.50) // Safe conservative fallback
    }
}

pub fn calculate_cost_usd(model: &str, prompt_tokens: i64, completion_tokens: i64) -> f64 {
    let (in_rate, out_rate) = model_pricing_per_1m(model);
    let cost = (prompt_tokens.max(0) as f64 / 1_000_000.0) * in_rate
        + (completion_tokens.max(0) as f64 / 1_000_000.0) * out_rate;
    (cost * 1_000_000.0).round() / 1_000_000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pricing_calculation_accuracy() {
        let cost = calculate_cost_usd("gpt-4o-mini", 1_000_000, 1_000_000);
        assert!((cost - 0.75).abs() < 1e-6);
        assert_eq!(calculate_cost_usd("ollama/llama3.2", 50_000, 10_000), 0.0);
    }
}
