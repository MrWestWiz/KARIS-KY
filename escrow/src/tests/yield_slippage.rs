//! Real-time yield slippage detection tests for the karis-ky escrow contract.
//!
//! Covers the yield slippage anomaly detection feature (#232):
//! - Configuration of `yield_slippage_threshold` at initialization
//! - Real-time slippage checks during investor claim
//! - Event emission when deviation exceeds threshold
//! - Edge cases: threshold bounds, disabled detection, zero threshold

#[cfg(test)]
use super::{default_init, setup, TARGET};
use crate::{EscrowError, LiquifactEscrow, YieldTier};
use soroban_sdk::{
    testutils::{Address as _, Events, Ledger as _},
    Address, Env, String, Vec,
};

// ──────────────────────────────────────────────────────────────────────────────
// Helpers
// ──────────────────────────────────────────────────────────────────────────────

/// Initialize an escrow with a yield slippage threshold.
fn init_with_slippage_threshold(
    client: &super::LiquifactEscrowClient<'_>,
    env: &Env,
    admin: &Address,
    sme: &Address,
    yield_bps: i64,
    threshold_bps: i64,
) {
    client.init(
        &admin,
        &soroban_sdk::String::from_str(env, "INV_SLIP"),
        &sme,
        &TARGET,
        &yield_bps,
        &0u64,
        &Address::generate(env),
        &None,
        &Address::generate(env),
        &None,
        &None,
        &None,
        &None,
        &None,
        &None,
        &None,
        &Some(threshold_bps),
        &None,
        &None,
        &None,
    );
}

/// Initialize an escrow with yield tiers and a slippage threshold.
fn init_with_tiers_and_slippage(
    client: &super::LiquifactEscrowClient<'_>,
    env: &Env,
    admin: &Address,
    sme: &Address,
    base_yield_bps: i64,
    tiers: Vec<YieldTier>,
    threshold_bps: i64,
) {
    client.init(
        &admin,
        &soroban_sdk::String::from_str(env, "TIER_SLIP"),
        &sme,
        &TARGET,
        &base_yield_bps,
        &0u64,
        &Address::generate(env),
        &None,
        &Address::generate(env),
        &Some(tiers),
        &None,
        &None,
        &None,
        &None,
        &None,
        &None,
        &Some(threshold_bps),
        &None,
        &None,
        &None,
    );
}

/// Fund an escrow, settle it, and return the investor address.
fn fund_settle_and_return_investor(
    client: &super::LiquifactEscrowClient<'_>,
    env: &Env,
) -> Address {
    let investor = Address::generate(env);
    client.fund(&investor, &TARGET);
    client.settle();
    investor
}

// ──────────────────────────────────────────────────────────────────────────────
// Init validation
// ──────────────────────────────────────────────────────────────────────────────

/// Threshold of 1 bps (0.01%) is the minimum valid non-zero threshold.
#[test]
fn init_accepts_minimum_threshold() {
    let env = Env::default();
    env.mock_all_auths();
    let (client, admin, sme) = setup(&env);

    // 1 bps is valid and enables detection
    init_with_slippage_threshold(&client, &env, &admin, &sme, 800i64, 1i64);

    let threshold = client.get_yield_slippage_threshold();
    assert_eq!(threshold, 1i64, "minimum threshold of 1 bps should be stored");
}

/// Threshold of 9_999 bps is valid (99.99%).
#[test]
fn init_accepts_threshold_just_below_max() {
    let env = Env::default();
    env.mock_all_auths();
    let (client, admin, sme) = setup(&env);

    // 9_999 bps is valid
    init_with_slippage_threshold(&client, &env, &admin, &sme, 800i64, 9_999i64);

    let threshold = client.get_yield_slippage_threshold();
    assert_eq!(threshold, 9_999i64, "threshold of 9_999 bps should be stored");
}

/// Threshold must be within valid range (0..=10_000 bps).
#[test]
#[should_panic]
fn init_rejects_threshold_above_max() {
    let env = Env::default();
    env.mock_all_auths();
    let (client, admin, sme) = setup(&env);

    // 10_001 bps exceeds the valid range [0..=10_000]
    init_with_slippage_threshold(&client, &env, &admin, &sme, 800i64, 10_001i64);
}

/// Threshold can be zero (disables slippage detection).
#[test]
fn init_accepts_zero_threshold() {
    let env = Env::default();
    env.mock_all_auths();
    let (client, admin, sme) = setup(&env);

    // Zero threshold is valid and disables detection
    init_with_slippage_threshold(&client, &env, &admin, &sme, 800i64, 0i64);

    let threshold = client.get_yield_slippage_threshold();
    assert_eq!(threshold, 0i64, "zero threshold should disable detection");
}

/// Threshold can be up to 10_000 bps (100%).
#[test]
fn init_accepts_max_threshold() {
    let env = Env::default();
    env.mock_all_auths();
    let (client, admin, sme) = setup(&env);

    // 10_000 bps is the maximum valid threshold (100%)
    init_with_slippage_threshold(&client, &env, &admin, &sme, 800i64, 10_000i64);

    let threshold = client.get_yield_slippage_threshold();
    assert_eq!(threshold, 10_000i64, "max threshold should be stored");
}

// ──────────────────────────────────────────────────────────────────────────────
// Slippage query function
// ──────────────────────────────────────────────────────────────────────────────

/// `get_yield_slippage_threshold()` returns configured threshold.
#[test]
fn get_threshold_returns_configured_value() {
    let env = Env::default();
    env.mock_all_auths();
    let (client, admin, sme) = setup(&env);

    init_with_slippage_threshold(&client, &env, &admin, &sme, 800i64, 150i64);

    let threshold = client.get_yield_slippage_threshold();
    assert_eq!(threshold, 150i64, "threshold should return configured value");
}

/// `get_yield_slippage_threshold()` returns 0 when not configured.
#[test]
fn get_threshold_returns_zero_when_unconfigured() {
    let env = Env::default();
    env.mock_all_auths();
    let (client, admin, sme) = setup(&env);

    // Initialize without explicit threshold (uses default None)
    default_init(&client, &env, &admin, &sme);

    let threshold = client.get_yield_slippage_threshold();
    assert_eq!(threshold, 0i64, "unconfigured threshold should default to 0");
}

/// `get_investor_yield_slippage()` computes expected, actual, and deviation.
#[test]
fn get_investor_yield_slippage_returns_correct_values() {
    let env = Env::default();
    env.mock_all_auths();
    let (client, admin, sme) = setup(&env);

    init_with_slippage_threshold(&client, &env, &admin, &sme, 800i64, 150i64);

    let investor = Address::generate(&env);
    // When investor has no deposit yet, effective yield is the base yield
    let (expected, actual, deviation) = client.get_investor_yield_slippage(&investor);

    assert_eq!(expected, 800i64, "expected yield should be base yield");
    assert_eq!(actual, 800i64, "actual yield should fall back to base");
    assert_eq!(deviation, 0i64, "deviation should be zero when yields match");
}

// ──────────────────────────────────────────────────────────────────────────────
// Slippage detection during claim
// ──────────────────────────────────────────────────────────────────────────────

/// When slippage detection is disabled (threshold = 0), claim succeeds without warning.
#[test]
fn claim_with_disabled_slippage_detection() {
    let env = Env::default();
    env.mock_all_auths();
    let (client, admin, sme) = setup(&env);

    // Initialize with zero threshold (disabled)
    init_with_slippage_threshold(&client, &env, &admin, &sme, 800i64, 0i64);

    let investor = fund_settle_and_return_investor(&client, &env);
    client.claim_investor_payout(&investor);

    // Should succeed without emitting a slippage warning
    let events = env.events().all();
    let slippage_events: Vec<_> = events
        .events()
        .iter()
        .filter(|evt| evt.topics.get(0).map_or(false, |t| {
            t.to_string().contains("yield_slip")
        }))
        .collect();
    assert_eq!(
        slippage_events.len(),
        0,
        "no slippage warning should be emitted when detection is disabled"
    );
}

/// When actual yield matches expected, no slippage warning is emitted.
#[test]
fn claim_with_matching_yields_no_warning() {
    let env = Env::default();
    env.mock_all_auths();
    let (client, admin, sme) = setup(&env);

    // Base yield 800 bps, threshold 150 bps
    init_with_slippage_threshold(&client, &env, &admin, &sme, 800i64, 150i64);

    let investor = fund_settle_and_return_investor(&client, &env);
    client.claim_investor_payout(&investor);

    // Actual yield equals base yield (no tier deviation), so no warning
    let events = env.events().all();
    let slippage_events: Vec<_> = events
        .events()
        .iter()
        .filter(|evt| evt.topics.get(0).map_or(false, |t| {
            t.to_string().contains("yield_slip")
        }))
        .collect();
    assert_eq!(
        slippage_events.len(),
        0,
        "no warning when deviation is 0 (matches base yield)"
    );
}

/// When deviation exceeds threshold, a slippage warning is emitted.
#[test]
fn claim_with_excessive_slippage_emits_warning() {
    let env = Env::default();
    env.mock_all_auths();
    let (client, admin, sme) = setup(&env);

    let base_yield = 800i64;
    let threshold = 100i64;
    let mut tiers = Vec::new(&env);
    tiers.push_back(YieldTier {
        min_lock_secs: 0u64,
        yield_bps: 1200i64, // Deviation of 400 bps > threshold of 100 bps
    });

    init_with_tiers_and_slippage(&client, &env, &admin, &sme, base_yield, tiers, threshold);

    let investor = Address::generate(&env);
    // Fund with commitment to get the higher yield
    client.fund_with_commitment(&investor, &TARGET, &0u64);
    client.settle();
    client.claim_investor_payout(&investor);

    // Should emit a slippage warning event
    let events = env.events().all();
    let slippage_events: Vec<_> = events
        .events()
        .iter()
        .filter(|evt| evt.topics.get(0).map_or(false, |t| {
            t.to_string().contains("yield_slip")
        }))
        .collect();

    assert_eq!(
        slippage_events.len(),
        1,
        "exactly one slippage warning should be emitted when deviation exceeds threshold"
    );
}

// ──────────────────────────────────────────────────────────────────────────────
// Slippage detection edge cases
// ──────────────────────────────────────────────────────────────────────────────

/// When deviation is just below threshold, warning is not emitted.
/// Base: 800 bps, Actual: 999 bps, Deviation: 199 bps, Threshold: 200 bps
/// Result: 199 <= 200 ⟹ No warning
#[test]
fn claim_with_deviation_just_below_threshold_no_warning() {
    let env = Env::default();
    env.mock_all_auths();
    let (client, admin, sme) = setup(&env);

    let base_yield = 800i64;
    let threshold = 200i64;
    let mut tiers = Vec::new(&env);
    tiers.push_back(YieldTier {
        min_lock_secs: 0u64,
        yield_bps: 999i64, // Deviation of 199 bps < threshold of 200 bps
    });

    init_with_tiers_and_slippage(&client, &env, &admin, &sme, base_yield, tiers, threshold);

    let investor = Address::generate(&env);
    client.fund_with_commitment(&investor, &TARGET, &0u64);
    client.settle();
    client.claim_investor_payout(&investor);

    let events = env.events().all();
    let slippage_events: Vec<_> = events
        .events()
        .iter()
        .filter(|evt| evt.topics.get(0).map_or(false, |t| {
            t.to_string().contains("yield_slip")
        }))
        .collect();

    assert_eq!(
        slippage_events.len(),
        0,
        "no warning when deviation is below threshold"
    );
}

/// When deviation exactly equals threshold, warning is **not** emitted (requires > threshold).
/// Base: 800 bps, Actual: 1000 bps, Deviation: 200 bps, Threshold: 200 bps
/// Result: 200 == 200 ⟹ No warning (boundary condition)
#[test]
fn claim_with_deviation_equal_to_threshold_no_warning() {
    let env = Env::default();
    env.mock_all_auths();
    let (client, admin, sme) = setup(&env);

    let base_yield = 800i64;
    let threshold = 200i64;
    let mut tiers = Vec::new(&env);
    tiers.push_back(YieldTier {
        min_lock_secs: 0u64,
        yield_bps: 1000i64, // Deviation of exactly 200 bps == threshold
    });

    init_with_tiers_and_slippage(&client, &env, &admin, &sme, base_yield, tiers, threshold);

    let investor = Address::generate(&env);
    client.fund_with_commitment(&investor, &TARGET, &0u64);
    client.settle();
    client.claim_investor_payout(&investor);

    let events = env.events().all();
    let slippage_events: Vec<_> = events
        .events()
        .iter()
        .filter(|evt| evt.topics.get(0).map_or(false, |t| {
            t.to_string().contains("yield_slip")
        }))
        .collect();

    assert_eq!(
        slippage_events.len(),
        0,
        "no warning when deviation equals threshold (requires > threshold)"
    );
}

/// When deviation is just above threshold, warning is emitted.
/// Base: 800 bps, Actual: 1001 bps, Deviation: 201 bps, Threshold: 200 bps
/// Result: 201 > 200 ⟹ Warning emitted (boundary + 1)
#[test]
fn claim_with_deviation_above_threshold_emits_warning() {
    let env = Env::default();
    env.mock_all_auths();
    let (client, admin, sme) = setup(&env);

    let base_yield = 800i64;
    let threshold = 200i64;
    let mut tiers = Vec::new(&env);
    tiers.push_back(YieldTier {
        min_lock_secs: 0u64,
        yield_bps: 1001i64, // Deviation of 201 bps > threshold of 200 bps
    });

    init_with_tiers_and_slippage(&client, &env, &admin, &sme, base_yield, tiers, threshold);

    let investor = Address::generate(&env);
    client.fund_with_commitment(&investor, &TARGET, &0u64);
    client.settle();
    client.claim_investor_payout(&investor);

    let events = env.events().all();
    let slippage_events: Vec<_> = events
        .events()
        .iter()
        .filter(|evt| evt.topics.get(0).map_or(false, |t| {
            t.to_string().contains("yield_slip")
        }))
        .collect();

    assert_eq!(
        slippage_events.len(),
        1,
        "warning should be emitted when deviation just exceeds threshold"
    );
}

/// Minimum non-zero threshold (1 bps) with minimal slippage just above it triggers warning.
/// Base: 800 bps, Actual: 802 bps, Deviation: 2 bps, Threshold: 1 bps
/// Result: 2 > 1 ⟹ Warning emitted (minimum threshold test)
#[test]
fn claim_with_minimum_threshold_and_slight_deviation_emits_warning() {
    let env = Env::default();
    env.mock_all_auths();
    let (client, admin, sme) = setup(&env);

    let base_yield = 800i64;
    let threshold = 1i64;  // Minimum non-zero threshold
    let mut tiers = Vec::new(&env);
    tiers.push_back(YieldTier {
        min_lock_secs: 0u64,
        yield_bps: 802i64, // Deviation of 2 bps > threshold of 1 bps
    });

    init_with_tiers_and_slippage(&client, &env, &admin, &sme, base_yield, tiers, threshold);

    let investor = Address::generate(&env);
    client.fund_with_commitment(&investor, &TARGET, &0u64);
    client.settle();
    client.claim_investor_payout(&investor);

    let events = env.events().all();
    let slippage_events: Vec<_> = events
        .events()
        .iter()
        .filter(|evt| evt.topics.get(0).map_or(false, |t| {
            t.to_string().contains("yield_slip")
        }))
        .collect();

    assert_eq!(
        slippage_events.len(),
        1,
        "warning should be emitted with minimum threshold (1 bps) when slippage exceeds it"
    );
}

/// Maximum threshold (10_000 bps = 100%) allows any deviation without warning.
/// Base: 800 bps, Actual: 10_000 bps, Deviation: 9_200 bps, Threshold: 10_000 bps
/// Result: 9_200 <= 10_000 ⟹ No warning (maximum threshold disables practical detection)
#[test]
fn claim_with_maximum_threshold_no_warning() {
    let env = Env::default();
    env.mock_all_auths();
    let (client, admin, sme) = setup(&env);

    let base_yield = 800i64;
    let threshold = 10_000i64;  // Maximum threshold (100%)
    let mut tiers = Vec::new(&env);
    tiers.push_back(YieldTier {
        min_lock_secs: 0u64,
        yield_bps: 10_000i64, // Deviation of 9_200 bps, still under max threshold
    });

    init_with_tiers_and_slippage(&client, &env, &admin, &sme, base_yield, tiers, threshold);

    let investor = Address::generate(&env);
    client.fund_with_commitment(&investor, &TARGET, &0u64);
    client.settle();
    client.claim_investor_payout(&investor);

    let events = env.events().all();
    let slippage_events: Vec<_> = events
        .events()
        .iter()
        .filter(|evt| evt.topics.get(0).map_or(false, |t| {
            t.to_string().contains("yield_slip")
        }))
        .collect();

    assert_eq!(
        slippage_events.len(),
        0,
        "maximum threshold (100%) should not emit warnings for any deviation"
    );
}

/// Idempotency: second claim does not re-emit warning.
#[test]
fn claim_idempotency_no_duplicate_warnings() {
    let env = Env::default();
    env.mock_all_auths();
    let (client, admin, sme) = setup(&env);

    let base_yield = 800i64;
    let threshold = 100i64;
    let mut tiers = Vec::new(&env);
    tiers.push_back(YieldTier {
        min_lock_secs: 0u64,
        yield_bps: 1200i64, // Deviation of 400 bps > threshold
    });

    init_with_tiers_and_slippage(&client, &env, &admin, &sme, base_yield, tiers, threshold);

    let investor = Address::generate(&env);
    client.fund_with_commitment(&investor, &TARGET, &0u64);
    client.settle();

    // First claim
    client.claim_investor_payout(&investor);
    let events_after_first = env.events().all().events().len();

    // Second claim (should be idempotent)
    client.claim_investor_payout(&investor);
    let events_after_second = env.events().all().events().len();

    // No new events should be emitted on the second claim
    assert_eq!(
        events_after_first, events_after_second,
        "second claim should not re-emit events"
    );
}

// ──────────────────────────────────────────────────────────────────────────────
// Issue #1030: event multiplicity and triple verification (new tests)
// ──────────────────────────────────────────────────────────────────────────────

/// Repeated blocked claims (before the commitment lock expires) must NOT emit
/// any YieldSlippageWarning.  Blocked claim paths exit before `detect_yield_slippage`.
#[test]
fn blocked_claim_emits_no_slippage_warning() {
    use soroban_sdk::testutils::Ledger as _;

    let env = Env::default();
    env.mock_all_auths();
    let (client, admin, sme) = setup(&env);

    // Tier gives a higher yield (deviation will exceed threshold once settled),
    // combined with a 1-hour commitment lock so the first claim attempt is blocked.
    let base_yield = 800i64;
    let threshold = 100i64;
    let mut tiers = Vec::new(&env);
    tiers.push_back(YieldTier {
        min_lock_secs: 3_600u64, // 1 hour lock
        yield_bps: 1_200i64,     // 400 bps deviation > 100 bps threshold
    });
    init_with_tiers_and_slippage(&client, &env, &admin, &sme, base_yield, tiers, threshold);

    let investor = Address::generate(&env);
    // Fund with the tier commitment.
    client.fund_with_commitment(&investor, &TARGET, &3_600u64);
    client.settle();

    // Attempt claim BEFORE lock expires → error 128 (InvestorCommitmentLockNotExpired).
    let _ = client.try_claim_investor_payout(&investor);

    // No slippage events should have been emitted.
    let events = env.events().all();
    let count_before_unlock: usize = events
        .iter()
        .filter(|(_, topics, _)| {
            topics
                .iter()
                .any(|t| format!("{t:?}").contains("yld_slip"))
        })
        .count();
    assert_eq!(
        count_before_unlock, 0,
        "blocked claim must not emit a YieldSlippageWarning"
    );

    // Advance time past lock, then claim successfully.
    let mut ledger = env.ledger().get();
    ledger.timestamp += 3_601;
    env.ledger().set(ledger);
    client.claim_investor_payout(&investor);

    let events2 = env.events().all();
    let count_after_unlock: usize = events2
        .iter()
        .filter(|(_, topics, _)| {
            topics
                .iter()
                .any(|t| format!("{t:?}").contains("yld_slip"))
        })
        .count();
    // Now the warning should fire exactly once (deviation 400 > threshold 100).
    assert_eq!(
        count_after_unlock, 1,
        "first successful claim must emit exactly one YieldSlippageWarning"
    );
}

/// A second `claim_investor_payout` call after a successful claim must emit
/// no additional YieldSlippageWarning (idempotency guard deduplicates).
#[test]
fn second_successful_claim_emits_no_duplicate_slippage_warning() {
    let env = Env::default();
    env.mock_all_auths();
    let (client, admin, sme) = setup(&env);

    let base_yield = 800i64;
    let threshold = 100i64;
    let mut tiers = Vec::new(&env);
    tiers.push_back(YieldTier {
        min_lock_secs: 0u64,
        yield_bps: 1_200i64, // deviation 400 bps > threshold 100 bps
    });
    init_with_tiers_and_slippage(&client, &env, &admin, &sme, base_yield, tiers, threshold);

    let investor = Address::generate(&env);
    client.fund_with_commitment(&investor, &TARGET, &0u64);
    client.settle();

    // First claim: should emit exactly one warning.
    client.claim_investor_payout(&investor);
    let events_after_first = env.events().all();
    let warnings_after_first: usize = events_after_first
        .iter()
        .filter(|(_, topics, _)| {
            topics
                .iter()
                .any(|t| format!("{t:?}").contains("yld_slip"))
        })
        .count();
    assert_eq!(
        warnings_after_first, 1,
        "first claim must emit exactly one YieldSlippageWarning"
    );

    // Second claim: idempotency guard fires before slippage check → no new events.
    // (try_claim_investor_payout returns error because already claimed — verify no new warning)
    let event_count_before = env.events().all().len();
    let _ = client.try_claim_investor_payout(&investor);
    let event_count_after = env.events().all().len();
    assert_eq!(
        event_count_before, event_count_after,
        "second claim attempt must not emit any new events (including YieldSlippageWarning)"
    );
}

/// When slippage detection is enabled but no slippage exists, claim completes
/// without touching other investors' storage.
#[test]
fn no_slippage_claim_does_not_mutate_other_investor_state() {
    let env = Env::default();
    env.mock_all_auths();
    let (client, admin, sme) = setup(&env);

    // Two investors; investor_a claims first with no deviation.
    init_with_slippage_threshold(&client, &env, &admin, &sme, 800i64, 150i64);

    let investor_a = Address::generate(&env);
    let investor_b = Address::generate(&env);

    // Fund: investor_a gets half, investor_b gets the other half to close.
    let half = TARGET / 2;
    client.fund(&investor_a, &half);
    client.fund(&investor_b, &(TARGET - half));
    client.settle();

    // investor_a claims first.
    client.claim_investor_payout(&investor_a);

    // investor_b must still be unclaimed.
    assert!(
        !client.is_investor_claimed(&investor_b),
        "investor_b must remain unclaimed after investor_a's claim"
    );

    // investor_b can still claim successfully.
    client.claim_investor_payout(&investor_b);
    assert!(
        client.is_investor_claimed(&investor_b),
        "investor_b must be claimable after investor_a's claim"
    );
}

/// The triple returned by `get_investor_yield_slippage` matches a manual
/// recomputation from the escrow struct and persistent storage.
#[test]
fn get_investor_yield_slippage_matches_raw_storage_recomputation() {
    let env = Env::default();
    env.mock_all_auths();
    let (client, admin, sme) = setup(&env);

    let base_yield = 800i64;
    let tier_yield = 1_200i64;
    let threshold = 100i64;
    let mut tiers = Vec::new(&env);
    tiers.push_back(YieldTier {
        min_lock_secs: 0u64,
        yield_bps: tier_yield,
    });
    init_with_tiers_and_slippage(&client, &env, &admin, &sme, base_yield, tiers, threshold);

    let investor = Address::generate(&env);
    client.fund_with_commitment(&investor, &TARGET, &0u64);

    // After deposit the effective yield is set; query before settlement.
    let (expected, actual, deviation) = client.get_investor_yield_slippage(&investor);

    // Manual recomputation:
    // expected = escrow.yield_bps (base yield)
    let escrow = client.get_escrow();
    let manual_expected = escrow.yield_bps;

    // actual = InvestorEffectiveYield (the tier yield locked at deposit)
    let manual_actual = client.get_investor_yield_bps(&investor);

    // deviation = abs(actual - expected)
    let manual_deviation = (manual_actual - manual_expected).abs();

    assert_eq!(
        expected, manual_expected,
        "expected_yield_bps must match escrow.yield_bps"
    );
    assert_eq!(
        actual, manual_actual,
        "actual_yield_bps must match get_investor_yield_bps"
    );
    assert_eq!(
        deviation, manual_deviation,
        "deviation_bps must equal abs(actual - expected)"
    );
    // Spot-check the values match the tier configuration.
    assert_eq!(expected, base_yield);
    assert_eq!(actual, tier_yield);
    assert_eq!(deviation, (tier_yield - base_yield).abs());
}

/// When an investor has never deposited, the getter falls back to the base yield
/// and returns zero deviation.
#[test]
fn get_investor_yield_slippage_no_deposit_returns_zero_deviation() {
    let env = Env::default();
    env.mock_all_auths();
    let (client, admin, sme) = setup(&env);
    init_with_slippage_threshold(&client, &env, &admin, &sme, 800i64, 150i64);

    let investor = Address::generate(&env);
    let (expected, actual, deviation) = client.get_investor_yield_slippage(&investor);
    assert_eq!(expected, 800i64);
    assert_eq!(actual, 800i64); // falls back to base
    assert_eq!(deviation, 0i64);
}
