//! User-facing trade-offs for variants of the same local model.
use crate::local_models::{format_bytes, gguf_identity, hub::Variant};

pub(super) fn download_size(bytes: u64) -> String {
    if bytes == 0 {
        "Size unknown".into()
    } else {
        format_bytes(bytes)
    }
}

pub(super) fn memory_guide() -> String {
    let device = super::hardware::device()
        .memory()
        .map(|memory| format!("This computer has {memory}. "))
        .unwrap_or_default();
    format!("{device}Leave memory for your apps and chat history.")
}

pub(super) fn exceeds_memory(bytes: u64, memory: Option<u64>) -> bool {
    memory.is_some_and(|total| total > 0 && bytes >= total)
}

pub(super) fn gguf_choices(
    mut variants: Vec<Variant>,
    memory: Option<u64>,
) -> Vec<(Variant, String, String)> {
    // Keep the variants in download-size order. Highlight a common starting point
    // only when there is one model family and its weights leave substantial headroom.
    let family = variants.first().map(|v| gguf_identity(&v.first).0);
    let same_family = variants
        .iter()
        .all(|v| Some(gguf_identity(&v.first).0) == family);
    let mut occurrences = std::collections::HashMap::new();
    for variant in &variants {
        let (name, code) = gguf_identity(&variant.first);
        *occurrences
            .entry((name.to_owned(), code.map(str::to_ascii_uppercase)))
            .or_insert(0) += 1;
    }
    variants.sort_by_key(|v| (v.size == 0, v.size));
    let smallest = match variants.as_slice() {
        [first, next, ..]
            if same_family
                && first.size > 0
                && first.size < next.size
                && variants.last().is_some_and(|v| v.size > 0) =>
        {
            Some(first.size)
        }
        _ => None,
    };
    let preferred = variants.iter().position(|v| {
        let (name, code) = gguf_identity(&v.first);
        same_family
            && code.is_some_and(|q| q.eq_ignore_ascii_case("Q4_K_M"))
            && occurrences[&(name.to_owned(), Some("Q4_K_M".to_owned()))] == 1
            && v.size > 0
            && memory.is_some_and(|m| v.size <= m / 2)
    });
    if let Some(i) = preferred {
        variants[..=i].rotate_right(1);
    }
    variants
        .into_iter()
        .enumerate()
        .map(|(index, v)| {
            let (model, code) = gguf_identity(&v.first);
            let upper = code.map(str::to_ascii_uppercase);
            let duplicate = occurrences[&(model.to_owned(), upper.clone())] > 1;
            let (tier, advice) = gguf_tradeoff(upper.as_deref());
            let name = match (code, duplicate, same_family) {
                (_, true, _) => v.first.name.clone(),
                (Some(code), _, true) => format!("{tier} · {code}"),
                (Some(code), _, false) => format!("{model} · {code}"),
                _ => model.to_owned(),
            };
            let mut detail = if index == 0 && preferred.is_some() {
                "A good first choice for everyday use. The files are at most half the size of this computer’s total memory.".to_owned()
            } else if smallest == Some(v.size) {
                format!("Smallest download. {advice}")
            } else {
                advice.to_owned()
            };
            if exceeds_memory(v.size, memory) {
                detail.push_str(
                    " The download alone is at least as large as this computer’s memory.",
                );
            }
            (v, name, detail)
        })
        .collect()
}

fn gguf_tradeoff(code: Option<&str>) -> (&'static str, &'static str) {
    match code.unwrap_or("") {
        "IQ1_S" | "IQ1_M" | "TQ1_0" | "TQ2_0" | "Q1_0" | "Q2_0" | "Q2_K" | "Q2_K_S" | "IQ2_XXS"
        | "IQ2_XS" | "IQ2_S" | "IQ2_M" => (
            "Very compact",
            "Choose when memory is tight. Heavy compression can make answers less reliable.",
        ),
        "IQ3_XXS" => (
            "Extra compact",
            "A smaller 3-bit option than IQ3_S for the same model.",
        ),
        "IQ3_S" => (
            "Compact",
            "Choose over IQ3_XXS when you can spare more memory for answer quality.",
        ),
        "IQ3_XS" | "IQ3_M" | "Q3_K_S" | "Q3_K_M" | "Q3_K_L" => (
            "Compact",
            "Uses less memory than most 4-bit versions of the same model, with some loss of accuracy.",
        ),
        "Q4_K_M" | "Q4_K_S" | "Q4_0" | "Q4_1" | "IQ4_XS" | "IQ4_NL" | "MXFP4" => (
            "Balanced",
            "Balances memory use and answer quality for this model.",
        ),
        "Q5_K_S" | "Q5_K_M" | "Q5_0" | "Q5_1" | "Q6_K" => (
            "Higher precision",
            "Choose when answer quality matters more than the memory savings of a 4-bit version.",
        ),
        "Q8_0" | "Q8_1" => (
            "High precision",
            "Light compression keeps the weights close to the original and needs more memory.",
        ),
        "BF16" | "F16" | "F32" => (
            "Floating point",
            "Uses much more memory than a compressed version. Useful when preserving precision matters.",
        ),
        _ => (
            "Publisher variant",
            "The filename gives no familiar precision rating. Use the download sizes to compare versions.",
        ),
    }
}

pub(super) fn mirai_edition(method: Option<&str>) -> Option<&str> {
    match method? {
        "mirai-xs" => Some("Extra-small edition"),
        "mirai-s" => Some("Small edition"),
        "mirai-m" => Some("Medium edition"),
        "mirai-l" => Some("Large edition"),
        "mirai-xl" => Some("Extra-large edition"),
        "mirai-dash" => Some("Dash edition"),
        "" => None,
        method => Some(method),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::local_models::hub::ModelFile;

    fn variant(path: &str, size: u64) -> Variant {
        Variant {
            first: ModelFile {
                repo: "test/Model-GGUF".into(),
                revision: "a".repeat(40),
                name: path.into(),
            },
            files: vec![],
            size,
        }
    }

    #[test]
    fn compact_sharded_versions_explain_the_tradeoff_before_download() {
        let choices = gguf_choices(
            vec![
                variant("IQ3_S/Model-IQ3_S-00001-of-00003.gguf", 120),
                variant("Q2_0/Model-Q2_0.gguf", 102),
                variant("IQ2_XS/Model-IQ2_XS-00001-of-00002.gguf", 98),
                variant("IQ3_XXS/Model-IQ3_XXS-00001-of-00002.gguf", 110),
            ],
            Some(115),
        );
        let labels: Vec<_> = choices.iter().map(|(_, name, _)| name.as_str()).collect();
        assert_eq!(
            labels,
            [
                "Very compact · IQ2_XS",
                "Very compact · Q2_0",
                "Extra compact · IQ3_XXS",
                "Compact · IQ3_S"
            ]
        );
        assert!(choices[0].2.contains("Smallest download"));
        assert!(choices[2].2.contains("smaller 3-bit"));
        assert!(choices[3].2.contains("more memory for answer quality"));
        assert!(choices[3].2.contains("computer’s memory"));
    }

    #[test]
    fn advice_depends_on_memory_known_precision_and_unambiguous_identity() {
        for (size, memory, suggested) in [
            (20, Some(40), true),
            (21, Some(40), false),
            (20, None, false),
            (0, Some(40), false),
        ] {
            let options = gguf_choices(vec![variant("Q4_K_M.gguf", size)], memory);
            assert_eq!(options[0].2.contains("good first choice"), suggested);
        }
        let ordered = gguf_choices(
            vec![
                variant("Model-Q2_0.gguf", 10),
                variant("Model-Q4_K_M.gguf", 20),
            ],
            Some(40),
        );
        assert_eq!(ordered[0].1, "Balanced · Q4_K_M");
        assert!(ordered[1].2.contains("Smallest download"));
        let options = gguf_choices(
            vec![
                variant("v1/Model-Q4_K_M.gguf", 10),
                variant("v2/Model-Q4_K_M.gguf", 10),
                variant("Other-Q9_NEW.gguf", 0),
            ],
            Some(100),
        );
        assert_ne!(options[0].1, options[1].1);
        assert!(options[2].1.contains("Other"));
        assert!(options[2].2.contains("no familiar precision"));
        assert!(
            options
                .iter()
                .all(|v| !v.2.contains("good first choice") && !v.2.contains("Smallest download"))
        );
        assert_eq!(download_size(0), "Size unknown");
    }
}
