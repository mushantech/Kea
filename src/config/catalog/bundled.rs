//! Small offline reference, checked against models.dev on 2027-01-02.
//! Keep exact model IDs. The live directory and provider values take priority.
use super::{Facts, Pricing, Source};
use crate::config::pricing::{Rates, Tier};

fn rates(input: f64, output: f64, read: f64, write: Option<f64>) -> Rates {
    Rates {
        input,
        output,
        cache_read: Some(read),
        cache_write: write,
        cache_write_1h: None,
    }
}

pub(super) fn lookup(id: &str) -> Option<Facts> {
    let mut tiers = Vec::new();
    let mut above = |above, rates| tiers.push(Tier { above, rates });
    let (context, output, base) = match id {
        "gpt-6.3-astra" | "gpt-6.2-astra" => {
            above(272_000, rates(16., 60., 0.8, Some(20.)));
            (1_050_000, 128_000, rates(8., 40., 0.4, Some(10.)))
        }
        "gpt-6.2-sol" | "gpt-6.1-sol" => {
            above(272_000, rates(4., 15., 0.2, Some(5.)));
            (1_050_000, 128_000, rates(2., 10., 0.1, Some(2.5)))
        }
        "gpt-6.1-terra" => {
            above(272_000, rates(2., 7.5, 0.1, Some(2.5)));
            (1_050_000, 128_000, rates(1., 5., 0.05, Some(1.25)))
        }
        "gpt-5.5" => {
            above(272_000, rates(10., 45., 1., None));
            (1_050_000, 128_000, rates(5., 30., 0.5, None))
        }
        "gpt-5.4" => {
            above(272_000, rates(5., 22.5, 0.5, None));
            (1_050_000, 128_000, rates(2.5, 15., 0.25, None))
        }
        "gpt-5.4-mini" => (400_000, 128_000, rates(0.75, 4.5, 0.075, None)),
        "gpt-5.4-nano" => (400_000, 128_000, rates(0.2, 1.25, 0.02, None)),
        "gpt-5.3-codex" | "gpt-5.2" => (400_000, 128_000, rates(1.75, 14., 0.175, None)),
        "gpt-5.1" => (400_000, 128_000, rates(1.25, 10., 0.125, None)),
        "gpt-4.1" => (1_047_576, 32_768, rates(2., 8., 0.5, None)),
        "gpt-4o" => (128_000, 16_384, rates(2.5, 10., 1.25, None)),
        "gpt-4o-mini" => (128_000, 16_384, rates(0.15, 0.6, 0.075, None)),
        "claude-opus-5-6" | "claude-opus-5-5" => {
            (1_000_000, 128_000, rates(4., 20., 0.2, Some(5.)))
        }
        "claude-opus-5" | "claude-opus-4-8" | "claude-opus-4-7" | "claude-opus-4-6" => {
            (1_000_000, 128_000, rates(5., 25., 0.5, Some(6.25)))
        }
        "claude-opus-4-5" | "claude-opus-4-5-20251101" => {
            (200_000, 64_000, rates(5., 25., 0.5, Some(6.25)))
        }
        "claude-sonnet-5-6" | "claude-sonnet-5-5" => {
            (1_000_000, 128_000, rates(2., 10., 0.1, Some(2.5)))
        }
        "claude-sonnet-5" => (1_000_000, 128_000, rates(2., 10., 0.2, Some(2.5))),
        "claude-sonnet-4-6" => (1_000_000, 128_000, rates(3., 15., 0.3, Some(3.75))),
        "claude-haiku-5-5" => {
            above(100_000, rates(0.5, 2.5, 0.05, Some(0.625)));
            (1_000_000, 128_000, rates(0.1, 0.5, 0.01, Some(0.125)))
        }
        "claude-haiku-4-5" | "claude-haiku-4-5-20251001" => {
            (200_000, 64_000, rates(1., 5., 0.1, Some(1.25)))
        }
        "glm-5.4" | "glm-5.3" | "glm-5.2" => (1_000_000, 131_072, rates(1.4, 4.4, 0.26, Some(0.))),
        "glm-5.3-flash" => (1_000_000, 131_072, rates(0.15, 0.5, 0.03, Some(0.))),
        "glm-5.1" => (202_752, 131_072, rates(1.4, 4.4, 0.26, Some(0.))),
        "glm-5" => (202_752, 131_072, rates(1., 3.2, 0.2, Some(0.))),
        "qwen4-max" => (1_000_000, 262_144, rates(1.413, 4.24, 0.071, Some(1.767))),
        "qwen4-35b-a3b" => (1_000_000, 262_144, rates(0.06, 0.36, 0.003, Some(0.075))),
        "qwen3.8-flash" => (1_000_000, 131_072, rates(0.113, 0.382, 0.014, Some(0.177))),
        "qwen3.8-max" => (1_000_000, 131_072, rates(2., 6., 0.25, Some(2.5))),
        "qwen3.7-max" => (1_000_000, 131_072, rates(2.5, 7.5, 0.5, Some(3.125))),
        "qwen3.6-plus" => {
            above(256_000, rates(2., 6., 0.2, Some(2.5)));
            (1_000_000, 65_536, rates(0.5, 3., 0.05, Some(0.625)))
        }
        "qwen3.5-flash" => (1_000_000, 65_536, rates(0.1, 0.4, 0.01, Some(0.125))),
        "deepseek-v4-pro" => (1_048_576, 393_216, rates(0.66, 1.98, 0.022, None)),
        "deepseek-v4-flash" => (1_048_576, 393_216, rates(0.15, 0.6, 0.003, None)),
        "gemini-3.1-pro-preview" => {
            above(200_000, rates(4., 18., 0.4, None));
            (1_048_576, 65_536, rates(2., 12., 0.2, None))
        }
        "gemini-3.5-flash" | "gemini-3.6-flash" | "gemini-3.7-flash" | "gemini-3.8-flash" => {
            (1_048_576, 65_536, rates(1.5, 7.5, 0.15, None))
        }
        "minimax-m4" => (1_000_000, 262_144, rates(0.8, 3.1, 0.05, None)),
        _ => return None,
    };
    Some(Facts {
        context: Some(context),
        output: Some(output),
        pricing: Some(Pricing {
            base,
            tiers,
            source: Source::Bundled,
        }),
        source: Source::Bundled,
    })
}
