/**
 * Swap Batch Compression (#525)
 * ─────────────────────────────
 * Off-chain utility to compress / decompress arrays of swap records using
 * Node's built-in zlib (deflate/inflate) so no extra dependencies are needed.
 *
 * Compression is applied to the JSON-serialised batch before transmission or
 * storage, reducing payload size for large batches.
 */
const zlib = require("zlib");
const MAX_BATCH_SIZE = 100;

/**
 * Typed error thrown by decompressBatchSwaps for corrupt or invalid input.
 *
 * @property {string} code  Machine-readable error code:
 *   - "ERR_DECOMPRESS"  – zlib inflate failed (truncated or corrupt bytes)
 *   - "ERR_PARSE"       – inflate succeeded but the payload is not valid JSON
 *   - "ERR_NOT_ARRAY"   – JSON parsed but the top-level value is not an array
 */
class BatchDecodeError extends Error {
  constructor(message, code, cause) {
    super(message);
    this.name = "BatchDecodeError";
    this.code = code;
    if (cause !== undefined) this.cause = cause;
  }
}

// ── Helpers ──────────────────────────────────────────────────────────────────
function validateSwaps(swaps) {
  if (!Array.isArray(swaps) || swaps.length === 0)
    throw new TypeError("swaps must be a non-empty array.");
  if (swaps.length > MAX_BATCH_SIZE)
    throw new RangeError(`Batch size ${swaps.length} exceeds maximum of ${MAX_BATCH_SIZE}.`);
  for (let i = 0; i < swaps.length; i++) {
    if (!swaps[i] || typeof swaps[i] !== "object")
      throw new TypeError(`Swap at index ${i} must be an object.`);
  }
}

// ── Core ─────────────────────────────────────────────────────────────────────
/**
 * Compress an array of swap records into a Buffer.
 *
 * @param {object[]} swaps
 * @returns {Buffer} deflate-compressed bytes
 */
function compressBatchSwaps(swaps) {
  validateSwaps(swaps);
  const json = JSON.stringify(swaps);
  const buffer = Buffer.from(json, "utf8");
  return zlib.deflateSync(buffer, { level: zlib.constants.Z_BEST_COMPRESSION });
}

/**
 * Decompress a Buffer produced by compressBatchSwaps back into swap records.
 *
 * @param {Buffer} compressed
 * @returns {object[]}
 * @throws {TypeError}         if compressed is not a Buffer or Uint8Array
 * @throws {BatchDecodeError}  if the bytes cannot be inflated, the payload is
 *                             not valid JSON, or the parsed value is not an array
 */
function decompressBatchSwaps(compressed) {
  if (!Buffer.isBuffer(compressed) && !(compressed instanceof Uint8Array))
    throw new TypeError("compressed must be a Buffer.");
  const payload = Buffer.from(compressed);

  let raw;
  try {
    raw = zlib.inflateSync(payload).toString("utf8");
  } catch (err) {
    throw new BatchDecodeError(
      "Decompressed data is not valid zlib deflate output.",
      "ERR_DECOMPRESS",
      err,
    );
  }

  let swaps;
  try {
    swaps = JSON.parse(raw);
  } catch (err) {
    throw new BatchDecodeError(
      "Decompressed data is not valid JSON.",
      "ERR_PARSE",
      err,
    );
  }

  if (!Array.isArray(swaps))
    throw new BatchDecodeError("Decompressed data is not an array.", "ERR_NOT_ARRAY");

  return swaps;
}

async function compressBatchSwapsAsync(swaps) {
  return new Promise((resolve, reject) => {
    try {
      resolve(compressBatchSwaps(swaps));
    } catch (error) {
      reject(error);
    }
  });
}

async function decompressBatchSwapsAsync(compressed) {
  return new Promise((resolve, reject) => {
    try {
      resolve(decompressBatchSwaps(compressed));
    } catch (error) {
      reject(error);
    }
  });
}

module.exports = {
  BatchDecodeError,
  compressBatchSwaps,
  compressBatchSwapsAsync,
  decompressBatchSwaps,
  decompressBatchSwapsAsync,
  MAX_BATCH_SIZE,
};
