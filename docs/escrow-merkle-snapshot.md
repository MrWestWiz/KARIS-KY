# Merkle Tree Snapshot for Funding Close

This document describes the Merkle tree alternative for the `FundingCloseSnapshot`,
the storage/computation tradeoffs, and how off-chain verifiers can validate investor
contributions using Merkle proofs.

## Motivation

The `FundingCloseSnapshot` struct is small and constant-sized (44 bytes + XDR overhead).
It stores only aggregate data: `total_principal`, `funding_target`, and ledger metadata.
**It does not store individual investor addresses or amounts.**

However, when an escrow has 1,000 or more investors, the total on-chain state is
substantial because each investor has independent **persistent** storage entries:

| Per-investor key | Size (approx) |
|-----------------|---------------|
| `InvestorContribution(Address)` | ~48 bytes |
| `InvestorEffectiveYield(Address)` | ~44 bytes |
| `InvestorClaimNotBefore(Address)` | ~44 bytes |
| `InvestorClaimed(Address)` | ~44 bytes |

At 1,000 investors, this totals approximately **180 KB** of persistent storage.

## Normative Leaf Encoding

This section is the authoritative specification that the on-chain verifier, off-chain SDK helper, and integration tests all implement. All three MUST agree on this encoding.

### Field order

```
leaf_data = address_string_bytes || contribution_be_bytes
leaf      = keccak256(leaf_data)
```

1. **Address bytes** (`address_string_bytes`): the investor `Address` serialised via its Soroban strkey `String`, then converted to its UTF-8 byte representation. For a standard Stellar G-strkey this is 56 ASCII bytes; for a contract address (C-strkey) it is also 56 bytes. The length is variable and not length-prefixed.
2. **Contribution bytes** (`contribution_be_bytes`): the investor's contribution as a **big-endian 16-byte signed integer** (`i128`). The contribution is the raw base-unit amount recorded in `DataKey::InvestorContribution(Address)` at funding close. Exactly 16 bytes, no length prefix.
3. **No separator** between the two fields — the leaf preimage is the direct concatenation.

### Domain separation

Interior (parent) nodes are always 64 bytes (two concatenated 32-byte child hashes). Leaves are `len(address_bytes) + 16` bytes, which is at least 56 + 16 = 72 bytes for any valid Stellar address. Because leaf preimages are strictly longer than 64 bytes, an adversary cannot construct a leaf that collides with an interior node — this provides second-preimage resistance without an explicit domain-separation prefix.

### Sibling ordering (sorted pair hashing)

When combining a node with its sibling at each level of the tree, the two 32-byte hashes are sorted lexicographically before concatenation:

```
(left, right) = sort(current, sibling)   -- lexicographic order on [u8; 32]
parent        = keccak256(left || right)
```

Sorting ensures that the proof is independent of the leaf's position in the tree (left vs. right child), so the same proof vector is valid regardless of how the off-chain tree is laid out. This prevents proof malleability from position swapping.

### Worked example: two-investor tree

Consider an escrow with two investors at funding close:

```
Investor A: address = "GABCDEFGHIJKLMNOPQRSTUVWXYZ234567ABCDEFGHIJKLMNOPQRSTUVW"
            contribution = 50_000_000  (50 USDC, 7 decimals)

Investor B: address = "GCAPTAINAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
            contribution = 30_000_000  (30 USDC, 7 decimals)
```

**Step 1 — build the two leaves:**

```
addr_A_bytes = UTF-8("GABCDEFGHIJKLMNOPQRSTUVWXYZ234567ABCDEFGHIJKLMNOPQRSTUVW")  -- 56 bytes
contrib_A_be = 0x00_00_00_00_02_FA_F0_80 padded to 16 bytes = 0x00000000000000000000000002FAF080

leaf_A_preimage = addr_A_bytes || contrib_A_be   -- 72 bytes total
leaf_A          = keccak256(leaf_A_preimage)     -- 32 bytes

addr_B_bytes = UTF-8("GCAPTAINAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA")  -- 56 bytes
contrib_B_be = 0x00000000000000000000000001C9C380  (30_000_000 in big-endian i128)

leaf_B_preimage = addr_B_bytes || contrib_B_be
leaf_B          = keccak256(leaf_B_preimage)
```

**Step 2 — combine into the root:**

```
(left, right) = sort(leaf_A, leaf_B)   -- lexicographic comparison of the 32-byte hashes
root          = keccak256(left || right)   -- 64-byte preimage
```

**Step 3 — proof for investor A:**

```
proof = [leaf_B]   -- the sibling at depth 1
```

**Verification path:**

```
computed_leaf = keccak256(addr_A_bytes || contrib_A_be)
(l, r)        = sort(computed_leaf, proof[0])   -- i.e. sort(computed_leaf, leaf_B)
computed_root = keccak256(l || r)
assert computed_root == stored_root
```

The on-chain `verify_investor_proof_impl` follows this exact path.

### Single-leaf tree

When only one investor funded the escrow the tree has a single leaf. The root equals the leaf hash directly (no sibling combination step). The proof vector is empty (`proof.len() == 0`).

```
root  = keccak256(addr_bytes || contrib_be)
proof = []
```

`verify_investor_proof` returns `true` when `proof` is empty and the stored root equals the recomputed leaf hash.



Instead of iterating all investor entries on-chain (which is expensive or impossible
in a single Soroban invocation), the contract stores a single **32-byte Merkle root**
at funding close:

- **Key**: `DataKey::FundingCloseMerkleRoot`
- **Type**: `BytesN<32>`
- **Hash function**: Keccak-256 (via `env.crypto().keccak256()`)
- **Leaf encoding**: `keccak256(address_string_bytes || contribution_be_bytes)`
- **Tree construction**: Binary Merkle tree with sorted sibling pairs for determinism

### Where the root is written

The root is set **once** at the moment the escrow transitions to `status == 1` (funded),
alongside `FundingCloseSnapshot`. It is **immutable** thereafter (like the snapshot itself).

At writing time, the root is the **empty Merkle root** (`keccak256("")`). This serves as
a placeholder anchor. The actual tree is constructed **off-chain** by an indexer that
has access to all investor contribution events. The admin can update the root later
if needed, or the off-chain verifier uses the root directly with the off-chain tree.

### Verification entrypoint

[`LiquifactEscrow::verify_investor_proof`] accepts:
- `investor: Address`
- `contribution: i128`
- `proof: Vec<BytesN<32>>` — the Merkle proof path (sibling hashes)

Returns `true` when the computed root matches the stored root.

## Benchmark Results

### Snapshot size at N investors

| Investors | Snapshot struct size | Per-investor persistent storage |
|-----------|---------------------|-------------------------------|
| 10        | 44 bytes            | ~1.8 KB                       |
| 100       | 44 bytes            | ~18 KB                        |
| 1,000     | 44 bytes            | ~180 KB                       |
| 10,000    | 44 bytes            | ~1.8 MB                       |

The snapshot itself is **constant O(1)** regardless of investor count. The Merkle
root adds a fixed **32 bytes** to instance storage.

### Merkle proof size

Proof depth = `ceil(log2(N))`. At each level, one 32-byte sibling is included.

| Investors | Proof depth | Proof size |
|-----------|------------|------------|
| 10        | 4          | 128 bytes  |
| 100       | 7          | 224 bytes  |
| 1,000     | 10         | 320 bytes  |
| 10,000    | 14         | 448 bytes  |

A proof for 1,000 investors is only **320 bytes** — well within Soroban's argument
size limits.

## Storage/Computation Tradeoff

### Without Merkle tree (current)
- **Storage**: O(N) persistent entries (one per investor)
- **Verification**: Cannot verify on-chain without iterating all investors
- **Gas cost for verification**: O(N) — too expensive for large N

### With Merkle tree
- **Storage**: O(1) additional instance storage (32-byte root)
- **Verification**: O(log N) hash operations (10 hashes for 1,000 investors)
- **Gas cost for verification**: O(log N) — feasible for any practical N
- **Off-chain work**: O(N log N) to build the tree (one-time, at funding close)

### When to use Merkle proofs

- **Use Merkle proofs** when: escrow has > 50 investors, or when you need
  on-chain verification of pro-rata shares without iterating storage.
- **Skip Merkle proofs** when: escrow has < 50 investors and verification
  is done off-chain via the existing `compute_investor_payout` view function.

## Security Considerations

### Second-preimage resistance
The leaf encoding uses `keccak256(address || contribution)` with domain separation
via fixed-width big-endian encoding of the contribution. An attacker cannot create
a valid leaf that collides with an interior node because:
1. Address strings are variable-length; contribution bytes are fixed 16 bytes
2. Interior nodes are always 64 bytes (two concatenated 32-byte hashes)
3. The sorted sibling order prevents proof malleability

### Trust model
The Merkle root is set at funding close by the contract itself. It is **immutable**
once written. An off-chain indexer reconstructs the tree from escrow events.
If the indexer's tree is incorrect, proofs will not validate against the on-chain
root — this is a fail-safe design.

The current implementation writes the **empty Merkle root** as a placeholder.
Future iterations can add an `update_funding_close_merkle_root` admin entrypoint
to replace the placeholder with the actual tree root once computed off-chain.

### Proof verification complexity
`verify_investor_proof` performs `1 + proof.len()` Keccak-256 hashes. Each hash
is a host function call that costs CPU but no additional storage I/O. For 1,000
investors (10-deep tree), this is 11 hashes — well within Soroban's budget.

## References

- [escrow-pro-rata.md](escrow-pro-rata.md) — pro-rata payout mathematics
- [escrow-snapshot.md](escrow-snapshot.md) — FundingCloseSnapshot lifecycle
- [ADR-003](adr/ADR-003-settlement-flow.md) — settlement flow and snapshot immutability
- [ADR-007](adr/ADR-007-storage-key-evolution.md) — additive key policy (used for `FundingCloseMerkleRoot`)
