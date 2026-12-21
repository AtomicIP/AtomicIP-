/**
 * Swap Batch Compression (#525)
 * ─────────────────────────────
 * Off-chain utility to compress / decompress arrays of swap records using
 * Node's built-in zlib (deflate/inflate) so no extra dependencies are needed.
 *
 * Compression is applied to the JSON-serialised batch before transmission or
 * storage, reducing payload size for large batches.
 *
 * Decompression is bounded (#1445): output is capped at MAX_DECOMPRESSED_BYTES
 * so a small "decompression bomb" cannot exhaust memory, and the parsed array
 * must not exceed MAX_BATCH_SIZE items.
 */

const zlib = require('zlib');
const { promisify } = require('util');

const deflateAsync = promisify(zlib.deflate);
const inflateAsync = promisify(zlib.inflate);

const MAX_BATCH_SIZE = 100;
const MAX_DECOMPRESSED_BYTES = 10 * 1024 * 1024; // 10 MiB

/**
 * Typed error thrown by decompressBatchSwaps for corrupt or invalid input (#1564).
 *
 * @property {string} code  Machine-readable error code:
 *   - "ERR_DECOMPRESS"  - zlib inflate failed (truncated or corrupt bytes)
 *   - "ERR_PARSE"       - inflate succeeded but the payload is not valid JSON
 *   - "ERR_NOT_ARRAY"   - JSON parsed but the top-level value is not an array
 */
class BatchDecodeError extends Error {
  constructor(message, code, cause) {
    super(message);
    this.name = 'BatchDecodeError';
    this.code = code;
    if (cause !== undefined) this.cause = cause;
  }
}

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

function validateCompressedInput(compressed) {
  if (!Buffer.isBuffer(compressed) && !(compressed instanceof Uint8Array)) {
    throw new TypeError('compressed must be a Buffer.');
  }
}

function mapInflateError(err) {
  if (err && err.code === 'ERR_BUFFER_TOO_LARGE') {
    return new RangeError(
      `Decompressed payload exceeds ${MAX_DECOMPRESSED_BYTES} bytes.`
    );
  }
  return new BatchDecodeError(
    'Decompressed data is not valid zlib deflate output.',
    'ERR_DECOMPRESS',
    err
  );
}

/**
 * Parse decompressed JSON and enforce the array shape and item cap (#1445).
 */
function parseSwapsJson(buffer) {
  let swaps;
  try {
    swaps = JSON.parse(buffer.toString('utf8'));
  } catch (err) {
    throw new BatchDecodeError('Decompressed data is not valid JSON.', 'ERR_PARSE', err);
  }
  if (!Array.isArray(swaps)) {
    throw new BatchDecodeError('Decompressed data is not an array.', 'ERR_NOT_ARRAY');
  }
  if (swaps.length > MAX_BATCH_SIZE) {
    throw new RangeError(
      `Decompressed batch size ${swaps.length} exceeds maximum of ${MAX_BATCH_SIZE}.`
    );
  }
  return swaps;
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
 * Throws RangeError if the output would exceed MAX_DECOMPRESSED_BYTES or the
 * parsed array would exceed MAX_BATCH_SIZE items (#1445).
 *
 * @param {Buffer} compressed
 * @returns {object[]}
 */
function decompressBatchSwaps(compressed) {
  validateCompressedInput(compressed);

  let buffer;
  try {
    buffer = zlib.inflateSync(Buffer.from(compressed), {
      maxOutputLength: MAX_DECOMPRESSED_BYTES
    });
  } catch (err) {
    throw mapInflateError(err);
  }
  return parseSwapsJson(buffer);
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
 * Non-blocking variant of decompressBatchSwaps (#1446, #1445).
 *
 * @param {Buffer} compressed
 * @returns {Promise<object[]>}
 */
async function decompressBatchSwapsAsync(compressed) {
  validateCompressedInput(compressed);

  let buffer;
  try {
    buffer = await inflateAsync(Buffer.from(compressed), {
      maxOutputLength: MAX_DECOMPRESSED_BYTES
    });
  } catch (err) {
    throw mapInflateError(err);
  }
  return parseSwapsJson(buffer);
}

module.exports = {
  BatchDecodeError,
  compressBatchSwaps,
  compressBatchSwapsAsync,
  decompressBatchSwaps,
  decompressBatchSwapsAsync,
  MAX_BATCH_SIZE,
  MAX_DECOMPRESSED_BYTES
};
