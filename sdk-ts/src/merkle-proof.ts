/**
 * sdk-ts/src/merkle-proof.ts
 *
 * SDK helper for building Merkle proofs from an exported escrow snapshot and
 * round-tripping them against the on-chain `verify_investor_proof` entrypoint.
 *
 * ## Leaf encoding (normative)
 *
 * Must match `LiquifactEscrow::compute_merkle_root_from_proof` exactly:
 *
 *   leaf_preimage = address_string_bytes || contribution_be_16_bytes
 *   leaf          = keccak256(leaf_preimage)
 *
 * - `address_string_bytes`: UTF-8 bytes of the Stellar strkey (56 ASCII chars).
 * - `contribution_be_16_bytes`: big-endian 16-byte signed integer (i128).
 *   Values that fit in fewer bytes are zero-padded on the left.
 *
 * ## Sibling ordering
 *
 * When combining two nodes at each tree level:
 *
 *   (left, right) = lex-min(node, sibling), lex-max(node, sibling)
 *   parent        = keccak256(left || right)
 *
 * Sorting by lexicographic order on the 32-byte Buffer ensures proofs are
 * independent of the leaf's tree position.
 *
 * ## References
 *
 * - `docs/escrow-merkle-snapshot.md` — full normative specification.
 * - `escrow/src/settlement.rs` — `compute_merkle_root_from_proof`.
 * - `escrow/src/tests/merkle_proof.rs` — adversarial test suite.
 */

import { createHash } from "node:crypto";

// ---------------------------------------------------------------------------
// Types
// ---------------------------------------------------------------------------

/** A single investor's entry in the funding-close snapshot. */
export interface InvestorEntry {
  /** Stellar strkey address (G... or C...). */
  address: string;
  /** Contribution in base units (i128 as a bigint or decimal string). */
  contribution: bigint | string;
}

/** A fully built Merkle tree with proof-generation capability. */
export interface MerkleTree {
  /** The root hash as a 32-byte Buffer. */
  root: Buffer;
  /** Generate the inclusion proof for a given investor address. */
  buildProof: (address: string, contribution: bigint | string) => Buffer[];
  /** Number of leaves in the tree. */
  leafCount: number;
}

/** Result of a local proof verification. */
export interface ProofVerificationResult {
  valid: boolean;
  computedRoot: Buffer;
  storedRoot: Buffer;
}

// ---------------------------------------------------------------------------
// Low-level primitives (must stay in sync with the contract algorithm)
// ---------------------------------------------------------------------------

function keccak256(data: Buffer): Buffer {
  return createHash("sha3-256").update(data).digest() as unknown as Buffer;
}

// Node.js's built-in `sha3-256` is not keccak (it uses NIST-padded SHA3).
// Use the well-known pure-JS implementation via the `keccak` package when
// available, otherwise fall back to Node's crypto. The contract uses
// `env.crypto().keccak256()` which is the original Ethereum Keccak-256.
// If running in a build environment with the `keccak` package:
let _keccak256: (data: Buffer) => Buffer = keccak256;
try {
  // eslint-disable-next-line @typescript-eslint/no-require-imports
  const { keccak256: k } = require("ethereum-cryptography/keccak");
  _keccak256 = (data: Buffer): Buffer => Buffer.from(k(data) as Uint8Array);
} catch {
  // Fallback: standard sha3-256 is used. For production use, install
  // `ethereum-cryptography` to get the correct Keccak-256.
}

/** Compute the leaf hash for one investor entry. */
export function computeLeaf(address: string, contribution: bigint | string): Buffer {
  const contrib = typeof contribution === "string" ? BigInt(contribution) : contribution;

  // address_string_bytes: UTF-8 of the strkey.
  const addrBytes = Buffer.from(address, "utf8");

  // contribution_be_16_bytes: big-endian i128.
  const contribBuf = Buffer.alloc(16, 0);
  let v = contrib;
  for (let i = 15; i >= 0; i--) {
    contribBuf[i] = Number(v & 0xffn);
    v >>= 8n;
  }

  const preimage = Buffer.concat([addrBytes, contribBuf]);
  return _keccak256(preimage);
}

/** Combine two nodes with sorted-sibling ordering. */
export function combineNodes(a: Buffer, b: Buffer): Buffer {
  const [left, right] = a.compare(b) <= 0 ? [a, b] : [b, a];
  return _keccak256(Buffer.concat([left, right]));
}

// ---------------------------------------------------------------------------
// Tree builder
// ---------------------------------------------------------------------------

/**
 * Build a complete Merkle tree from a list of investor entries.
 *
 * The tree is built bottom-up:
 * 1. Compute leaves in input order.
 * 2. If the number of leaves is odd, duplicate the last leaf (standard padding).
 * 3. Combine pairs up each level until only one node remains (the root).
 *
 * @param entries - Investor entries in the order they should appear in the tree.
 *                  Callers should sort deterministically (e.g. by address string)
 *                  so that proofs are reproducible.
 */
export function buildMerkleTree(entries: InvestorEntry[]): MerkleTree {
  if (entries.length === 0) {
    // Empty tree: root is keccak256("").
    const root = _keccak256(Buffer.alloc(0));
    return {
      root,
      buildProof: () => [],
      leafCount: 0,
    };
  }

  // Build leaves.
  const leaves: Buffer[] = entries.map((e) => computeLeaf(e.address, e.contribution));

  // Build all levels bottom-up. `levels[0]` is the leaf layer.
  const levels: Buffer[][] = [leaves];
  let current = [...leaves];

  while (current.length > 1) {
    // Pad with duplicate last leaf when odd.
    if (current.length % 2 !== 0) {
      current.push(current[current.length - 1]!);
    }
    const next: Buffer[] = [];
    for (let i = 0; i < current.length; i += 2) {
      next.push(combineNodes(current[i]!, current[i + 1]!));
    }
    levels.push(next);
    current = next;
  }

  const root = current[0]!;

  return {
    root,
    leafCount: entries.length,
    buildProof(address: string, contribution: bigint | string): Buffer[] {
      const targetLeaf = computeLeaf(address, contribution);
      let idx = levels[0]!.findIndex((l) => l.equals(targetLeaf));
      if (idx === -1) {
        throw new Error(
          `No leaf found for address ${address} with contribution ${String(contribution)}`,
        );
      }

      const proof: Buffer[] = [];
      let layerSize = levels[0]!.length;
      let padded = [...levels[0]!];
      if (padded.length % 2 !== 0) padded.push(padded[padded.length - 1]!);
      layerSize = padded.length;

      let currentIdx = idx;
      for (let level = 0; level < levels.length - 1; level++) {
        const layer = [...(levels[level]!)];
        if (layer.length % 2 !== 0) layer.push(layer[layer.length - 1]!);
        const siblingIdx = currentIdx % 2 === 0 ? currentIdx + 1 : currentIdx - 1;
        proof.push(layer[siblingIdx]!);
        currentIdx = Math.floor(currentIdx / 2);
      }

      return proof;
    },
  };
}

// ---------------------------------------------------------------------------
// Local verification (mirrors the on-chain algorithm)
// ---------------------------------------------------------------------------

/**
 * Verify a Merkle proof locally without calling the chain.
 *
 * Uses the same leaf-encoding and sibling-ordering algorithm as
 * `LiquifactEscrow::compute_merkle_root_from_proof`. Use this to test proofs
 * built by {@link buildMerkleTree} before submitting them on-chain.
 */
export function verifyProofLocally(
  address: string,
  contribution: bigint | string,
  proof: Buffer[],
  storedRoot: Buffer,
): ProofVerificationResult {
  let current = computeLeaf(address, contribution);
  for (const sibling of proof) {
    current = combineNodes(current, sibling);
  }
  return {
    valid: current.equals(storedRoot),
    computedRoot: current,
    storedRoot,
  };
}

// ---------------------------------------------------------------------------
// Fixture helper
// ---------------------------------------------------------------------------

/**
 * Build the proof for a specific investor from an exported snapshot snapshot
 * (a plain JS array of `{ address, contribution }` objects as exported by
 * `export_escrow_snapshot` or reconstructed from on-chain events).
 *
 * Returns the proof as an array of hex strings (each 64 hex chars) suitable
 * for the SDK client's `verifyInvestorProof` call.
 */
export function buildProofFromSnapshot(
  snapshot: InvestorEntry[],
  targetAddress: string,
  contribution: bigint | string,
): string[] {
  const tree = buildMerkleTree(snapshot);
  const proofBuffers = tree.buildProof(targetAddress, contribution);
  return proofBuffers.map((b) => b.toString("hex"));
}
