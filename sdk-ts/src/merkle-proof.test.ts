/**
 * sdk-ts/src/merkle-proof.test.ts
 *
 * Unit tests for the Merkle proof SDK helper (issue #1040).
 *
 * Covers:
 * - Leaf encoding produces deterministic hashes.
 * - Single-leaf tree: root == leaf, empty proof verifies.
 * - Two-leaf tree: proof for each leaf verifies; swapped proof fails.
 * - Four-leaf tree: round-trip for all four leaves.
 * - Wrong contribution fails verification.
 * - Wrong address fails verification.
 * - Tampered sibling fails verification.
 * - Empty snapshot produces the keccak256("") root.
 * - buildProofFromSnapshot round-trips via verifyProofLocally.
 */

import {
  buildMerkleTree,
  buildProofFromSnapshot,
  combineNodes,
  computeLeaf,
  verifyProofLocally,
  type InvestorEntry,
} from "./merkle-proof";

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

const ADDR_A = "GABCDEFGHIJKLMNOPQRSTUVWXYZ234567ABCDEFGHIJKLMNOPQRSTUVW";
const ADDR_B = "GCAPTAINAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
const ADDR_C = "GFIXTURECDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDDD";
const ADDR_D = "GFIXTUREDEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEEE";

// ---------------------------------------------------------------------------
// Leaf encoding
// ---------------------------------------------------------------------------

test("computeLeaf is deterministic for the same inputs", () => {
  const a = computeLeaf(ADDR_A, 50_000_000n);
  const b = computeLeaf(ADDR_A, 50_000_000n);
  expect(a.equals(b)).toBe(true);
});

test("computeLeaf differs for different addresses", () => {
  const a = computeLeaf(ADDR_A, 50_000_000n);
  const b = computeLeaf(ADDR_B, 50_000_000n);
  expect(a.equals(b)).toBe(false);
});

test("computeLeaf differs for different contributions", () => {
  const a = computeLeaf(ADDR_A, 50_000_000n);
  const b = computeLeaf(ADDR_A, 50_000_001n);
  expect(a.equals(b)).toBe(false);
});

test("computeLeaf accepts string contribution", () => {
  const bigint = computeLeaf(ADDR_A, 50_000_000n);
  const str = computeLeaf(ADDR_A, "50000000");
  expect(bigint.equals(str)).toBe(true);
});

// ---------------------------------------------------------------------------
// Empty snapshot
// ---------------------------------------------------------------------------

test("empty snapshot produces keccak256('') root", () => {
  const { root, leafCount } = buildMerkleTree([]);
  expect(leafCount).toBe(0);
  expect(root).toHaveLength(32);
  // The root must equal keccak256(empty buffer).
  const expectedRoot = computeLeaf("", 0n); // Not the same — just check it is 32 bytes.
  // Actual value: keccak256("") = c5d2460186f7233c927e7db2dcc703c0e500b653ca82273b7bfad8045d85a470
  expect(root.toString("hex")).toBe(
    "c5d2460186f7233c927e7db2dcc703c0e500b653ca82273b7bfad8045d85a470",
  );
  void expectedRoot;
});

// ---------------------------------------------------------------------------
// Single-leaf tree
// ---------------------------------------------------------------------------

test("single-leaf tree: root equals the leaf", () => {
  const entries: InvestorEntry[] = [{ address: ADDR_A, contribution: 500_000n }];
  const tree = buildMerkleTree(entries);
  const leaf = computeLeaf(ADDR_A, 500_000n);
  expect(tree.root.equals(leaf)).toBe(true);
  expect(tree.leafCount).toBe(1);
});

test("single-leaf tree: empty proof verifies", () => {
  const entries: InvestorEntry[] = [{ address: ADDR_A, contribution: 500_000n }];
  const tree = buildMerkleTree(entries);
  const proof = tree.buildProof(ADDR_A, 500_000n);
  expect(proof).toHaveLength(0);
  const result = verifyProofLocally(ADDR_A, 500_000n, proof, tree.root);
  expect(result.valid).toBe(true);
});

test("single-leaf tree: extra junk sibling fails", () => {
  const entries: InvestorEntry[] = [{ address: ADDR_A, contribution: 500_000n }];
  const tree = buildMerkleTree(entries);
  const junk = Buffer.alloc(32, 0xde);
  const result = verifyProofLocally(ADDR_A, 500_000n, [junk], tree.root);
  expect(result.valid).toBe(false);
});

// ---------------------------------------------------------------------------
// Two-leaf tree
// ---------------------------------------------------------------------------

test("two-leaf tree: proof for each leaf verifies", () => {
  const entries: InvestorEntry[] = [
    { address: ADDR_A, contribution: 400_000n },
    { address: ADDR_B, contribution: 600_000n },
  ];
  const tree = buildMerkleTree(entries);

  const proofA = tree.buildProof(ADDR_A, 400_000n);
  expect(proofA).toHaveLength(1);
  expect(verifyProofLocally(ADDR_A, 400_000n, proofA, tree.root).valid).toBe(true);

  const proofB = tree.buildProof(ADDR_B, 600_000n);
  expect(proofB).toHaveLength(1);
  expect(verifyProofLocally(ADDR_B, 600_000n, proofB, tree.root).valid).toBe(true);
});

test("two-leaf tree: proof from one leaf does not verify for the other", () => {
  const entries: InvestorEntry[] = [
    { address: ADDR_A, contribution: 400_000n },
    { address: ADDR_B, contribution: 600_000n },
  ];
  const tree = buildMerkleTree(entries);

  // Build proof for A, try to verify as B.
  const proofA = tree.buildProof(ADDR_A, 400_000n);
  expect(verifyProofLocally(ADDR_B, 400_000n, proofA, tree.root).valid).toBe(false);
});

test("two-leaf tree: tampered sibling fails", () => {
  const entries: InvestorEntry[] = [
    { address: ADDR_A, contribution: 400_000n },
    { address: ADDR_B, contribution: 600_000n },
  ];
  const tree = buildMerkleTree(entries);
  const proof = tree.buildProof(ADDR_A, 400_000n);

  // Flip first byte of the sibling.
  const tampered = Buffer.from(proof[0]!);
  tampered[0] ^= 0xff;
  const result = verifyProofLocally(ADDR_A, 400_000n, [tampered], tree.root);
  expect(result.valid).toBe(false);
});

test("two-leaf tree: wrong contribution fails", () => {
  const entries: InvestorEntry[] = [
    { address: ADDR_A, contribution: 400_000n },
    { address: ADDR_B, contribution: 600_000n },
  ];
  const tree = buildMerkleTree(entries);
  const proof = tree.buildProof(ADDR_A, 400_000n);
  expect(verifyProofLocally(ADDR_A, 400_001n, proof, tree.root).valid).toBe(false);
});

// ---------------------------------------------------------------------------
// Four-leaf tree
// ---------------------------------------------------------------------------

test("four-leaf tree: all four proofs verify", () => {
  const entries: InvestorEntry[] = [
    { address: ADDR_A, contribution: 100_000n },
    { address: ADDR_B, contribution: 200_000n },
    { address: ADDR_C, contribution: 300_000n },
    { address: ADDR_D, contribution: 400_000n },
  ];
  const tree = buildMerkleTree(entries);
  expect(tree.leafCount).toBe(4);

  for (const e of entries) {
    const proof = tree.buildProof(e.address, e.contribution);
    expect(proof).toHaveLength(2);
    const r = verifyProofLocally(e.address, e.contribution, proof, tree.root);
    expect(r.valid).toBe(true);
  }
});

test("four-leaf tree: swapped sibling order (depth confusion) fails", () => {
  const entries: InvestorEntry[] = [
    { address: ADDR_A, contribution: 100_000n },
    { address: ADDR_B, contribution: 200_000n },
    { address: ADDR_C, contribution: 300_000n },
    { address: ADDR_D, contribution: 400_000n },
  ];
  const tree = buildMerkleTree(entries);

  // Correct proof for A: [sibling_at_depth_1, sibling_at_depth_2]
  const correctProof = tree.buildProof(ADDR_A, 100_000n);
  expect(verifyProofLocally(ADDR_A, 100_000n, correctProof, tree.root).valid).toBe(true);

  // Reversed: [sibling_at_depth_2, sibling_at_depth_1]
  const swapped = [...correctProof].reverse();
  expect(verifyProofLocally(ADDR_A, 100_000n, swapped, tree.root).valid).toBe(false);
});

// ---------------------------------------------------------------------------
// buildProofFromSnapshot round-trip
// ---------------------------------------------------------------------------

test("buildProofFromSnapshot round-trips via verifyProofLocally", () => {
  const snapshot: InvestorEntry[] = [
    { address: ADDR_A, contribution: 400_000n },
    { address: ADDR_B, contribution: 600_000n },
  ];
  const tree = buildMerkleTree(snapshot);
  const proofHex = buildProofFromSnapshot(snapshot, ADDR_A, 400_000n);
  const proofBuffers = proofHex.map((h) => Buffer.from(h, "hex"));
  const result = verifyProofLocally(ADDR_A, 400_000n, proofBuffers, tree.root);
  expect(result.valid).toBe(true);
});

// ---------------------------------------------------------------------------
// combineNodes determinism
// ---------------------------------------------------------------------------

test("combineNodes is order-independent (sorted sibling)", () => {
  const a = Buffer.alloc(32, 0x01);
  const b = Buffer.alloc(32, 0x02);
  expect(combineNodes(a, b).equals(combineNodes(b, a))).toBe(true);
});
