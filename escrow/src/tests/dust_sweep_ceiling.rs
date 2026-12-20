/// Decimals-aware dust-sweep ceiling tests (issue #1041).
///
/// Tests cover:
/// - `dust_sweep_ceiling_for_decimals` unit invariants (pure function, no Env required).
/// - Integration: sweep accepted at ceiling, rejected at ceiling+1 for typical assets.
/// - Hostile decimal values (zero, huge / overflow) fall back to the absolute backstop.
/// - Escrow with no token-metadata cache falls back to `MAX_DUST_SWEEP_AMOUNT`.
use super::*;
use soroban_sdk::{Address, Env, String};

use crate::constants::{
    dust_sweep_ceiling_for_decimals, DUST_SWEEP_POLICY_PERMILLE, MAX_DUST_SWEEP_AMOUNT,
};
use crate::types::TokenMetadataCache;
use crate::DataKey;

// ---------------------------------------------------------------------------
// Pure-function unit tests for `dust_sweep_ceiling_for_decimals`
// ---------------------------------------------------------------------------

#[test]
fn ceiling_for_7_decimal_token_is_permille_of_unit() {
    // Stellar USDC has 7 decimals: 10^7 = 10_000_000, / 1000 = 10_000.
    assert_eq!(
        dust_sweep_ceiling_for_decimals(7),
        10_000_000i128 / DUST_SWEEP_POLICY_PERMILLE,
        "7-decimal ceiling should be 10_000 base units"
    );
    assert_eq!(dust_sweep_ceiling_for_decimals(7), 10_000i128);
}

#[test]
fn ceiling_for_typical_stellar_assets() {
    // 6-decimal token (e.g. USDC-EVM style): 10^6 / 1000 = 1_000.
    assert_eq!(dust_sweep_ceiling_for_decimals(6), 1_000i128);
    // 4-decimal token: 10^4 / 1000 = 10.
    assert_eq!(dust_sweep_ceiling_for_decimals(4), 10i128);
    // 12-decimal token: 10^12 / 1000 = 1_000_000_000; capped at MAX_DUST_SWEEP_AMOUNT.
    assert_eq!(
        dust_sweep_ceiling_for_decimals(12),
        MAX_DUST_SWEEP_AMOUNT,
        "high-decimal token ceiling must be pinned at the absolute backstop"
    );
}

#[test]
fn ceiling_for_zero_decimals_falls_back_to_backstop() {
    // 10^0 = 1; 1 / 1000 = 0 (integer division) -> backstop.
    assert_eq!(
        dust_sweep_ceiling_for_decimals(0),
        MAX_DUST_SWEEP_AMOUNT,
        "zero-decimal token must fall back to absolute backstop"
    );
}

#[test]
fn ceiling_for_one_decimal_falls_back_to_backstop() {
    // 10^1 = 10; 10 / 1000 = 0 (integer division) -> backstop.
    assert_eq!(
        dust_sweep_ceiling_for_decimals(1),
        MAX_DUST_SWEEP_AMOUNT,
        "one-decimal token must fall back to absolute backstop"
    );
}

#[test]
fn ceiling_for_two_decimals_falls_back_to_backstop() {
    // 10^2 = 100; 100 / 1000 = 0 (integer division) -> backstop.
    assert_eq!(
        dust_sweep_ceiling_for_decimals(2),
        MAX_DUST_SWEEP_AMOUNT,
        "two-decimal token must fall back to absolute backstop"
    );
}

#[test]
fn ceiling_for_three_decimals_is_one_base_unit() {
    // 10^3 = 1_000; 1_000 / 1_000 = 1.
    assert_eq!(
        dust_sweep_ceiling_for_decimals(3),
        1i128,
        "three-decimal token policy ceiling is exactly 1 base unit"
    );
}

#[test]
fn ceiling_for_hostile_huge_decimals_falls_back_to_backstop() {
    // decimals = 39: 10^39 overflows i128::MAX (~1.7e38) -> backstop.
    assert_eq!(
        dust_sweep_ceiling_for_decimals(39),
        MAX_DUST_SWEEP_AMOUNT,
        "overflowing decimals must fall back to absolute backstop"
    );
    // decimals = u32::MAX: same overflow path.
    assert_eq!(
        dust_sweep_ceiling_for_decimals(u32::MAX),
        MAX_DUST_SWEEP_AMOUNT,
        "u32::MAX decimals must fall back to absolute backstop"
    );
}

#[test]
fn ceiling_is_always_at_most_max_dust_sweep_amount() {
    // Property: for all plausible decimals the ceiling is <= MAX_DUST_SWEEP_AMOUNT.
    for dec in [0u32, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 15, 18, 20, 38, 39, u32::MAX] {
        let ceil = dust_sweep_ceiling_for_decimals(dec);
        assert!(
            ceil <= MAX_DUST_SWEEP_AMOUNT,
            "decimals={dec}: ceiling {ceil} exceeds absolute backstop {MAX_DUST_SWEEP_AMOUNT}"
        );
    }
}

#[test]
fn ceiling_is_always_positive() {
    // Property: the function never returns zero or negative.
    for dec in [0u32, 1, 2, 3, 7, 12, 38, 39, 100, u32::MAX] {
        let ceil = dust_sweep_ceiling_for_decimals(dec);
        assert!(
            ceil > 0,
            "decimals={dec}: ceiling must be positive, got {ceil}"
        );
    }
}

// ---------------------------------------------------------------------------
// Integration tests: sweep accepted at ceiling, rejected at ceiling+1
// ---------------------------------------------------------------------------

/// Shared init helper: creates a settled escrow backed by a real SAC token,
/// mints a balance into the escrow contract, and injects the given `decimals`
/// into the token-metadata cache so the sweep logic uses the supplied value.
fn setup_settled_with_decimals(
    env: &Env,
    decimals: u32,
    contract_balance: i128,
) -> (
    crate::LiquifactEscrowClient<'_>,
    soroban_sdk::Address, // treasury
    soroban_sdk::Address, // escrow contract id
) {
    let sac = env.register_stellar_asset_contract_v2(Address::generate(env));
    let token_id = sac.address();
    let sac_admin = soroban_sdk::token::StellarAssetClient::new(env, &token_id);

    let escrow_id = env.register(crate::LiquifactEscrow, ());
    let client = crate::LiquifactEscrowClient::new(env, &escrow_id);
    let admin = Address::generate(env);
    let sme = Address::generate(env);
    let treasury = Address::generate(env);

    client.init(
        &admin,
        &String::from_str(env, "INV-CEIL"),
        &sme,
        &1_000i128,
        &800i64,
        &0u64,
        &token_id,
        &None,
        &treasury,
        &None,
        &None,
        &None,
        &None,
        &None,
        &None,
        &None,
        &None,
        &None,
        &None,
    );

    // Force the escrow to settled status so sweep is permitted.
    env.as_contract(&escrow_id, || {
        let mut escrow: crate::types::InvoiceEscrow = env
            .storage()
            .instance()
            .get(&DataKey::Escrow)
            .expect("escrow must exist");
        escrow.status = 2; // settled
        env.storage().instance().set(&DataKey::Escrow, &escrow);

        // Inject the requested decimals into the token-metadata cache.
        let cache = TokenMetadataCache {
            decimals,
            cached_at_ledger_timestamp: env.ledger().timestamp(),
            cached_at_ledger_sequence: env.ledger().sequence(),
        };
        env.storage()
            .instance()
            .set(&DataKey::TokenMetadataCache, &cache);
    });

    // Mint balance into the escrow contract so sweeps have something to transfer.
    sac_admin.mint(&escrow_id, &contract_balance);

    (client, treasury, escrow_id)
}

#[test]
fn sweep_accepted_at_exact_ceiling_7_decimals() {
    let env = Env::default();
    env.budget().reset_unlimited();
    env.mock_all_auths();

    let ceiling = dust_sweep_ceiling_for_decimals(7); // 10_000
    let (client, _treasury, _) = setup_settled_with_decimals(&env, 7, ceiling * 2);

    // A sweep of exactly the ceiling must succeed and return the requested amount.
    let swept = client.sweep_terminal_dust(&ceiling);
    assert_eq!(swept, ceiling, "sweep at exact ceiling should return the ceiling amount");
}

#[test]
fn sweep_rejected_at_ceiling_plus_one_7_decimals() {
    let env = Env::default();
    env.budget().reset_unlimited();
    env.mock_all_auths();

    let ceiling = dust_sweep_ceiling_for_decimals(7); // 10_000
    let (client, _treasury, _) = setup_settled_with_decimals(&env, 7, ceiling * 2 + 1);

    let result = client.try_sweep_terminal_dust(&(ceiling + 1));
    assert_contract_error(result, EscrowError::SweepAmountExceedsMax);
}

#[test]
fn sweep_accepted_at_exact_ceiling_6_decimals() {
    let env = Env::default();
    env.budget().reset_unlimited();
    env.mock_all_auths();

    let ceiling = dust_sweep_ceiling_for_decimals(6); // 1_000
    let (client, _treasury, _) = setup_settled_with_decimals(&env, 6, ceiling * 2);

    let swept = client.sweep_terminal_dust(&ceiling);
    assert_eq!(swept, ceiling, "sweep at exact 6-decimal ceiling should succeed");
}

#[test]
fn sweep_rejected_at_ceiling_plus_one_6_decimals() {
    let env = Env::default();
    env.budget().reset_unlimited();
    env.mock_all_auths();

    let ceiling = dust_sweep_ceiling_for_decimals(6); // 1_000
    let (client, _treasury, _) = setup_settled_with_decimals(&env, 6, ceiling * 2 + 1);

    let result = client.try_sweep_terminal_dust(&(ceiling + 1));
    assert_contract_error(result, EscrowError::SweepAmountExceedsMax);
}

// ---------------------------------------------------------------------------
// Hostile decimal tests: zero and very large decimals
// ---------------------------------------------------------------------------

#[test]
fn sweep_ceiling_for_zero_decimals_is_backstop() {
    // Ceiling for 0-decimal token = MAX_DUST_SWEEP_AMOUNT.
    // A sweep of 1 must succeed; a sweep of MAX_DUST_SWEEP_AMOUNT must succeed.
    // A sweep of MAX_DUST_SWEEP_AMOUNT+1 must be rejected.
    let env = Env::default();
    env.budget().reset_unlimited();
    env.mock_all_auths();

    let backstop = MAX_DUST_SWEEP_AMOUNT;
    let (client, _treasury, _) =
        setup_settled_with_decimals(&env, 0, backstop * 2 + 1);

    // Sweep at backstop ceiling: accepted.
    let swept = client.sweep_terminal_dust(&backstop);
    assert_eq!(swept, backstop, "0-decimal token: sweep at backstop ceiling must succeed");
}

#[test]
fn sweep_ceiling_for_zero_decimals_rejects_above_backstop() {
    let env = Env::default();
    env.budget().reset_unlimited();
    env.mock_all_auths();

    let backstop = MAX_DUST_SWEEP_AMOUNT;
    let (client, _treasury, _) =
        setup_settled_with_decimals(&env, 0, backstop * 2 + 2);

    let result = client.try_sweep_terminal_dust(&(backstop + 1));
    assert_contract_error(result, EscrowError::SweepAmountExceedsMax);
}

#[test]
fn sweep_ceiling_for_huge_decimals_is_backstop() {
    // For decimals >= 39, `dust_sweep_ceiling_for_decimals` returns MAX_DUST_SWEEP_AMOUNT.
    // However, the SAC token reports 7 by default; we just inject 50 into the cache.
    let env = Env::default();
    env.budget().reset_unlimited();
    env.mock_all_auths();

    let backstop = MAX_DUST_SWEEP_AMOUNT;
    let (client, _treasury, _) =
        setup_settled_with_decimals(&env, 50, backstop * 2 + 1);

    // Sweep at backstop ceiling: accepted.
    let swept = client.sweep_terminal_dust(&backstop);
    assert_eq!(swept, backstop, "50-decimal (overflowing) token: sweep at backstop must succeed");
}

#[test]
fn sweep_ceiling_for_huge_decimals_rejects_above_backstop() {
    let env = Env::default();
    env.budget().reset_unlimited();
    env.mock_all_auths();

    let backstop = MAX_DUST_SWEEP_AMOUNT;
    let (client, _treasury, _) =
        setup_settled_with_decimals(&env, 50, backstop * 2 + 2);

    let result = client.try_sweep_terminal_dust(&(backstop + 1));
    assert_contract_error(result, EscrowError::SweepAmountExceedsMax);
}

// ---------------------------------------------------------------------------
// Fallback: no cache present means the absolute backstop applies
// ---------------------------------------------------------------------------

#[test]
fn sweep_without_cache_uses_absolute_backstop() {
    let env = Env::default();
    env.budget().reset_unlimited();
    env.mock_all_auths();

    let sac = env.register_stellar_asset_contract_v2(Address::generate(&env));
    let token_id = sac.address();
    let sac_admin = soroban_sdk::token::StellarAssetClient::new(&env, &token_id);

    let escrow_id = env.register(crate::LiquifactEscrow, ());
    let client = crate::LiquifactEscrowClient::new(&env, &escrow_id);
    let admin = Address::generate(&env);
    let sme = Address::generate(&env);
    let treasury = Address::generate(&env);

    client.init(
        &admin,
        &String::from_str(&env, "INV-NOCACHE"),
        &sme,
        &1_000i128,
        &800i64,
        &0u64,
        &token_id,
        &None,
        &treasury,
        &None,
        &None,
        &None,
        &None,
        &None,
        &None,
        &None,
        &None,
        &None,
        &None,
    );

    // Force settled and **remove** the cache to test the no-cache path.
    env.as_contract(&escrow_id, || {
        let mut escrow: crate::types::InvoiceEscrow = env
            .storage()
            .instance()
            .get(&DataKey::Escrow)
            .expect("escrow must exist");
        escrow.status = 2; // settled
        env.storage().instance().set(&DataKey::Escrow, &escrow);
        env.storage()
            .instance()
            .remove(&DataKey::TokenMetadataCache);
    });

    let backstop = MAX_DUST_SWEEP_AMOUNT;
    sac_admin.mint(&escrow_id, &(backstop * 2 + 1));

    // A sweep of MAX_DUST_SWEEP_AMOUNT must succeed (no cache -> backstop).
    let swept = client.sweep_terminal_dust(&backstop);
    assert_eq!(swept, backstop, "no-cache escrow must use absolute backstop");

    // A sweep of MAX_DUST_SWEEP_AMOUNT+1 must fail.
    sac_admin.mint(&escrow_id, &(backstop + 2));
    let result = client.try_sweep_terminal_dust(&(backstop + 1));
    assert_contract_error(result, EscrowError::SweepAmountExceedsMax);
}
