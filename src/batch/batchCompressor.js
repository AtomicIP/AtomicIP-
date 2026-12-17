/**
 * Swap Batch Compression (#525)
 * ─────────────────────────────
 * Off-chain utility to compress / decompress arrays of swap records using
 * Node's built-in zlib (deflate/inflate) so no extra dependencies are needed.
 *
 * Compression is applied to the JSON-serialised batch before transmission or
 * storage, reducing payload size for large batches.
 */

const zlib = require('zlib');
const { promisify } = require('util');

const deflateAsync = promisify(zlib.deflate);
const inflateAsync = promisify(zlib.inflate);

const MAX_BATCH_SIZE = 100;

// ── Helpers ───────────────────────────────────────────────────────────────────

function validateSwaps(swaps) {
  if (!Array.isArray(swaps) || swaps.length === 0) {
    throw new TypeError('swaps must be a non-empty array.');
  }
  if (swaps.length > MAX_BATCH_SIZE) {
    throw new RangeError(
      `Batch size ${swaps.length} exceeds maximum of ${MAX_BATCH_SIZE}.`
    );
  }
  for (let i = 0; i < swaps.length; i++) {
    if (!swaps[i] || typeof swaps[i] !== 'object') {
      throw new TypeError(`Swap at index ${i} must be an object.`);
    }
  }
}

// ── Core ──────────────────────────────────────────────────────────────────────

/**
 * Compress an array of swap records into a Buffer.
 *
 * @param {object[]} swaps
 * @returns {Buffer} deflate-compressed bytes
 */
function compressBatchSwaps(swaps) {
  validateSwaps(swaps);
  const json = JSON.stringify(swaps);
  const buffer = Buffer.from(json, 'utf8');
  return zlib.deflateSync(buffer, { level: zlib.constants.Z_BEST_COMPRESSION });
}

/**
 * Decompress a Buffer produced by compressBatchSwaps back into swap records.
 *
 * @param {Buffer} compressed
 * @returns {object[]}
 */
function decompressBatchSwaps(compressed) {
  if (!Buffer.isBuffer(compressed) && !(compressed instanceof Uint8Array)) {
    throw new TypeError('compressed must be a Buffer.');
  }

  const payload = Buffer.from(compressed);
  const json = zlib.inflateSync(payload).toString('utf8');
  const swaps = JSON.parse(json);
  if (!Array.isArray(swaps)) {
    throw new Error('Decompressed data is not an array.');
  }
  return swaps;
}

/**
 * Non-blocking variant of compressBatchSwaps (#1446).
 * Uses zlib's async deflate so the level-9 compression runs on the libuv
 * threadpool instead of blocking the event loop.
 *
 * @param {object[]} swaps
 * @returns {Promise<Buffer>}
 */
async function compressBatchSwapsAsync(swaps) {
  validateSwaps(swaps);
  const buffer = Buffer.from(JSON.stringify(swaps), 'utf8');
  return deflateAsync(buffer, { level: zlib.constants.Z_BEST_COMPRESSION });
}

/**
 * Non-blocking variant of decompressBatchSwaps (#1446).
 *
 * @param {Buffer} compressed
 * @returns {Promise<object[]>}
 */
async function decompressBatchSwapsAsync(compressed) {
  if (!Buffer.isBuffer(compressed) && !(compressed instanceof Uint8Array)) {
    throw new TypeError('compressed must be a Buffer.');
  }

  const json = (await inflateAsync(Buffer.from(compressed))).toString('utf8');
  const swaps = JSON.parse(json);
  if (!Array.isArray(swaps)) {
    throw new Error('Decompressed data is not an array.');
  }
  return swaps;
}

module.exports = {
  compressBatchSwaps,
  compressBatchSwapsAsync,
  decompressBatchSwaps,
  decompressBatchSwapsAsync,
  MAX_BATCH_SIZE
};
