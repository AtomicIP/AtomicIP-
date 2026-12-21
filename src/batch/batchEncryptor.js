/**
 * Swap Batch Encryption (#526)
 * ────────────────────────────
 * Off-chain utility to encrypt / decrypt arrays of swap records using
 * AES-256-GCM via Node's built-in `crypto` module.
 *
 * The wire format is:  [ 12-byte IV | 16-byte auth-tag | ciphertext ]
 * Authentication is built into GCM, so tampered ciphertext is rejected
 * automatically during decryption.
 *
 * Optional associated data (#1447): callers may pass an `aad` value (for
 * example the batch ID and schema version). It is authenticated but not
 * encrypted, so a ciphertext produced for one batch context cannot be
 * decrypted under another. The same `aad` must be supplied to decrypt.
 */

const crypto = require('crypto');

const ALGORITHM = 'aes-256-gcm';
const IV_LENGTH = 12; // 96-bit IV recommended for GCM
const TAG_LENGTH = 16; // 128-bit auth tag

// ── Helpers ───────────────────────────────────────────────────────────────────

function validateKey(key) {
  if (!Buffer.isBuffer(key) && !(key instanceof Uint8Array)) {
    throw new TypeError('key must be a Buffer or Uint8Array.');
  }
  if (key.length !== 32) {
    throw new RangeError('key must be exactly 32 bytes (AES-256).');
  }
}

function validateData(data) {
  if (!Buffer.isBuffer(data) && !(data instanceof Uint8Array)) {
    throw new TypeError('data must be a Buffer or Uint8Array.');
  }
}

function validateAad(aad) {
  if (aad === undefined || aad === null) {
    return;
  }
  const valid =
    typeof aad === 'string' ||
    Buffer.isBuffer(aad) ||
    aad instanceof Uint8Array;
  if (!valid) {
    throw new TypeError(
      'aad must be a string, Buffer or Uint8Array when provided.'
    );
  }
}

// ── Core ──────────────────────────────────────────────────────────────────────

/**
 * Encrypt a Buffer with AES-256-GCM.
 *
 * @param {Buffer} data  - plaintext bytes
 * @param {Buffer} key   - 32-byte key
 * @param {{ aad?: string|Buffer }} [options] - associated data bound to the ciphertext
 * @returns {Buffer}     - IV + auth-tag + ciphertext
 */
function encryptBatchSwaps(data, key, options = {}) {
  validateData(data);
  validateKey(key);
  const aad = options?.aad;
  validateAad(aad);

  const iv = crypto.randomBytes(IV_LENGTH);
  const cipher = crypto.createCipheriv(ALGORITHM, key, iv, {
    authTagLength: TAG_LENGTH
  });
  if (aad !== undefined && aad !== null) {
    cipher.setAAD(Buffer.from(aad));
  }
  const ct = Buffer.concat([cipher.update(data), cipher.final()]);
  const tag = cipher.getAuthTag();

  return Buffer.concat([iv, tag, ct]);
}

/**
 * Decrypt a Buffer produced by encryptBatchSwaps.
 * Throws if the key is wrong, the associated data does not match, or the
 * ciphertext has been tampered with.
 *
 * @param {Buffer} encrypted - IV + auth-tag + ciphertext
 * @param {Buffer} key       - 32-byte key
 * @param {{ aad?: string|Buffer }} [options] - associated data used at encryption
 * @returns {Buffer}         - plaintext bytes
 */
function decryptBatchSwaps(encrypted, key, options = {}) {
  validateData(encrypted);
  validateKey(key);
  const aad = options?.aad;
  validateAad(aad);

  if (encrypted.length < IV_LENGTH + TAG_LENGTH) {
    throw new RangeError('encrypted data is too short.');
  }

  const iv = encrypted.slice(0, IV_LENGTH);
  const tag = encrypted.slice(IV_LENGTH, IV_LENGTH + TAG_LENGTH);
  const ct = encrypted.slice(IV_LENGTH + TAG_LENGTH);
  const decipher = crypto.createDecipheriv(ALGORITHM, key, iv, {
    authTagLength: TAG_LENGTH
  });
  if (aad !== undefined && aad !== null) {
    decipher.setAAD(Buffer.from(aad));
  }
  decipher.setAuthTag(tag);

  try {
    return Buffer.concat([decipher.update(ct), decipher.final()]);
  } catch {
    throw new Error(
      'Decryption failed: invalid key, mismatched associated data, or tampered data.'
    );
  }
}

module.exports = { encryptBatchSwaps, decryptBatchSwaps };
