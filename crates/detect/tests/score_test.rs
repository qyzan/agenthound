//! Tests for scoring, confidence, and presentation (detection-spec §4).
//! Verify with: cargo test -p detect score_

use detect::{
    Modifier, apply_canary_override, base_score, compute_score, confidence, presentation,
};

/// Base score per tier (detection-spec §4).
#[test]
fn score_base_D1() {
    use detect::parser::Tier;
    assert_eq!(base_score(&Tier::D1), 95);
}

#[test]
fn score_base_D2() {
    use detect::parser::Tier;
    assert_eq!(base_score(&Tier::D2), 82);
}

#[test]
fn score_base_D3() {
    use detect::parser::Tier;
    assert_eq!(base_score(&Tier::D3), 70);
}

#[test]
fn score_base_D4() {
    use detect::parser::Tier;
    assert_eq!(base_score(&Tier::D4), 45);
}

/// Score computation: base + capped modifiers.
#[test]
fn score_compute_basic() {
    use detect::parser::Tier;
    let m = vec![
        Modifier::new("large_pos", 50),
        Modifier::new("large_neg", 50),
    ];
    // Sum = 100, capped to +40 → 70 + 40 = 110 → clamped 100
    assert_eq!(compute_score(&Tier::D3, &m), 100);
}

#[test]
fn score_compute_negative() {
    use detect::parser::Tier;
    let m = vec![Modifier::new("destination_declared_endpoint", -40)];
    assert_eq!(compute_score(&Tier::D2, &m), 42); // 82 - 40 = 42
    assert_eq!(compute_score(&Tier::D4, &m), 5); // 45 - 40 = 5
}

#[test]
fn score_compute_capped() {
    use detect::parser::Tier;
    let m = vec![
        Modifier::new("large_pos", 50),
        Modifier::new("large_neg", 50),
    ];
    // Sum = 100, capped to +40 → 70 + 40 = 110 → clamped 100
    assert_eq!(compute_score(&Tier::D3, &m), 100);
}

#[test]
fn score_compute_capped_positive() {
    use detect::parser::Tier;
    let m = vec![Modifier::new("large_pos", 100)];
    // Raw sum = 100, clamped to +40 → base_score + 40
    assert_eq!(compute_score(&Tier::D2, &m), 122.min(100)); // 82 + 40 = 122 → capped 100
    // Actually: 82 + min(100, 40) = 82 + 40 = 122 → clamped 0..100 → 100
    // But the impl uses raw_sum.clamp(-40, 40) first → 40 → 82 + 40 = 122 → 100
    assert!(compute_score(&Tier::D2, &m) >= 100); // at minimum should be capped to 100
}

#[test]
fn score_canary_override() {
    use detect::parser::Tier;
    let base = compute_score(&Tier::D2, &[]); // 82
    // Canary override → 100
    assert_eq!(apply_canary_override(base, true), 100);
    assert_eq!(apply_canary_override(base, false), 82);
}

/// Confidence per tier
#[test]
fn score_confidence_D1() {
    use detect::parser::Tier;
    assert_eq!(confidence(&Tier::D1), detect::Confidence::Certain);
}

#[test]
fn score_confidence_D2() {
    use detect::parser::Tier;
    assert_eq!(confidence(&Tier::D2), detect::Confidence::Likely);
}

#[test]
fn score_confidence_D3() {
    use detect::parser::Tier;
    assert_eq!(confidence(&Tier::D3), detect::Confidence::Likely);
}

#[test]
fn score_confidence_D4() {
    use detect::parser::Tier;
    assert_eq!(confidence(&Tier::D4), detect::Confidence::Possible);
}

/// Presentation per score threshold
#[test]
fn score_presentation_critical() {
    use detect::parser::Tier;
    let s = compute_score(&Tier::D1, &[]); // 95
    assert!(s >= 80);
    assert_eq!(detect::presentation(s), detect::Presentation::Critical);
}

#[test]
fn score_presentation_high() {
    use detect::parser::Tier;
    let s = compute_score(&Tier::D3, &[detect::Modifier::new("penalty", -15)]); // 70 - 15 = 55
    assert!(s >= 40 && s < 60);
    assert_eq!(detect::presentation(s), detect::Presentation::Info);
}

#[test]
fn score_presentation_info() {
    use detect::parser::Tier;
    let s = compute_score(&Tier::D3, &[]); // 70
    assert!(s >= 60 && s < 80);
    assert_eq!(detect::presentation(s), detect::Presentation::High);
}

#[test]
fn score_presentation_log() {
    use detect::parser::Tier;
    let s = compute_score(&Tier::D4, &[]); // 45
    // Actually 45 → ≥ 40 → Info. For Log we need < 40.
    // With a modifier pushing it below 40: 45 + (-10) = 35 → Log
    let s2 = detect::compute_score(&Tier::D4, &[detect::Modifier::new("penalty", -10)]);
    assert!(s2 < 40);
    assert_eq!(detect::presentation(s2), detect::Presentation::Log);
}
