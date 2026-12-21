const {
  BatchDecodeError,
  compressBatchSwaps,
  decompressBatchSwaps,
  MAX_BATCH_SIZE
} = require('../batch/batchCompressor');

const swap = (id) => ({ swapId: id, state: 'PENDING', amount: 1000 });

describe('compressBatchSwaps — validation', () => {
  test('throws TypeError on empty array', () => {
    expect(() => compressBatchSwaps([])).toThrow(TypeError);
  });
  test('throws TypeError on non-array', () => {
    expect(() => compressBatchSwaps(null)).toThrow(TypeError);
  });
  test('throws RangeError when batch exceeds MAX_BATCH_SIZE', () => {
    const big = Array.from({ length: MAX_BATCH_SIZE + 1 }, (_, i) =>
      swap(`s${i}`)
    );
    expect(() => compressBatchSwaps(big)).toThrow(RangeError);
  });
  test('throws TypeError when a swap entry is not an object', () => {
    expect(() => compressBatchSwaps(['not-an-object'])).toThrow(TypeError);
  });
});

describe('decompressBatchSwaps — validation', () => {
  test('throws TypeError on non-Buffer input', () => {
    expect(() => decompressBatchSwaps('not-a-buffer')).toThrow(TypeError);
  });
  test('throws on corrupted bytes', () => {
    expect(() => decompressBatchSwaps(Buffer.from('garbage'))).toThrow();
  });
});

describe("decompressBatchSwaps — BatchDecodeError typed errors (#1564)", () => {
  test("throws BatchDecodeError with code ERR_DECOMPRESS for truncated input", () => {
    const compressed = compressBatchSwaps([{ swapId: "x1", state: "PENDING", amount: 1 }]);
    const truncated = compressed.slice(0, Math.floor(compressed.length / 2));
    let err;
    try { decompressBatchSwaps(truncated); } catch (e) { err = e; }
    expect(err).toBeInstanceOf(BatchDecodeError);
    expect(err.code).toBe("ERR_DECOMPRESS");
    expect(err.cause).toBeDefined();
  });

  test("throws BatchDecodeError with code ERR_DECOMPRESS for random garbage bytes", () => {
    const garbage = Buffer.from([0x00, 0x01, 0x02, 0x03, 0xff, 0xfe]);
    let err;
    try { decompressBatchSwaps(garbage); } catch (e) { err = e; }
    expect(err).toBeInstanceOf(BatchDecodeError);
    expect(err.code).toBe("ERR_DECOMPRESS");
  });

  test("throws BatchDecodeError with code ERR_PARSE for non-JSON zlib payload", () => {
    const zlib = require("zlib");
    const notJson = zlib.deflateSync(Buffer.from("not json at all", "utf8"));
    let err;
    try { decompressBatchSwaps(notJson); } catch (e) { err = e; }
    expect(err).toBeInstanceOf(BatchDecodeError);
    expect(err.code).toBe("ERR_PARSE");
    expect(err.cause).toBeDefined();
  });

  test("throws BatchDecodeError with code ERR_NOT_ARRAY for non-array JSON", () => {
    const zlib = require("zlib");
    const objPayload = zlib.deflateSync(Buffer.from('{"key":"value"}', "utf8"));
    let err;
    try { decompressBatchSwaps(objPayload); } catch (e) { err = e; }
    expect(err).toBeInstanceOf(BatchDecodeError);
    expect(err.code).toBe("ERR_NOT_ARRAY");
    expect(err.message).toBe("Decompressed data is not an array.");
  });

  test("BatchDecodeError is an instance of Error", () => {
    const zlib = require("zlib");
    const notJson = zlib.deflateSync(Buffer.from("not json", "utf8"));
    let err;
    try { decompressBatchSwaps(notJson); } catch (e) { err = e; }
    expect(err).toBeInstanceOf(Error);
    expect(err.name).toBe("BatchDecodeError");
  });
});

describe('compressBatchSwaps / decompressBatchSwaps — round-trip', () => {
  test('single swap round-trips correctly', () => {
    const swaps = [swap('a1')];
    expect(decompressBatchSwaps(compressBatchSwaps(swaps))).toEqual(swaps);
  });

  test('multiple swaps round-trip correctly', () => {
    const swaps = [swap('b1'), swap('b2'), swap('b3')];
    expect(decompressBatchSwaps(compressBatchSwaps(swaps))).toEqual(swaps);
  });

  test('large batch (MAX_BATCH_SIZE) round-trips correctly', () => {
    const swaps = Array.from({ length: MAX_BATCH_SIZE }, (_, i) =>
      swap(`l${i}`)
    );
    expect(decompressBatchSwaps(compressBatchSwaps(swaps))).toEqual(swaps);
  });

  test('compressed output is smaller than raw JSON for large batch', () => {
    const swaps = Array.from({ length: 50 }, (_, i) => ({
      swapId: `swap-${i}`,
      state: 'PENDING',
      amount: 1000 + i,
      seller: 'GXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXX',
      buyer: 'GYYYYYYYYYYYYYYYYYYYYYYYYYYYYYYYYYYYYYYYYYYYYYYYYYYYYYYYY'
    }));
    const compressed = compressBatchSwaps(swaps);
    const raw = Buffer.from(JSON.stringify(swaps), 'utf8');
    expect(compressed.length).toBeLessThan(raw.length);
  });

  test('swap with nested fields round-trips correctly', () => {
    const swaps = [
      { swapId: 'n1', state: 'ACTIVE', amount: 500, meta: { tag: 'test' } }
    ];
    expect(decompressBatchSwaps(compressBatchSwaps(swaps))).toEqual(swaps);
  });
});

describe('compressBatchSwapsAsync / decompressBatchSwapsAsync (#1446)', () => {
  const crypto = require('crypto');
  const {
    compressBatchSwapsAsync,
    decompressBatchSwapsAsync
  } = require('../batch/batchCompressor');

  test('round-trips correctly', async () => {
    const swaps = [swap('x1'), swap('x2')];
    const compressed = await compressBatchSwapsAsync(swaps);
    expect(await decompressBatchSwapsAsync(compressed)).toEqual(swaps);
  });

  test('rejects (does not throw synchronously) on invalid input', async () => {
    await expect(compressBatchSwapsAsync([])).rejects.toThrow(TypeError);
    await expect(decompressBatchSwapsAsync('not-a-buffer')).rejects.toThrow(
      TypeError
    );
  });

  test('event loop stays responsive during a large compression', async () => {
    // Incompressible payload so level-9 deflate does real work.
    const swaps = Array.from({ length: MAX_BATCH_SIZE }, (_, i) => ({
      swapId: `big${i}`,
      blob: crypto.randomBytes(20 * 1024).toString('hex')
    }));

    let ticks = 0;
    let running = true;
    const spin = () => {
      if (!running) {
        return;
      }
      ticks++;
      setImmediate(spin);
    };
    setImmediate(spin);

    const compressed = await compressBatchSwapsAsync(swaps);
    running = false;

    // A synchronous implementation would block the loop and record zero ticks.
    expect(ticks).toBeGreaterThan(0);
    expect(await decompressBatchSwapsAsync(compressed)).toEqual(swaps);
  });
});

describe('decompression limits — bomb and oversized array (#1445)', () => {
  const zlib = require('zlib');
  const {
    decompressBatchSwapsAsync,
    MAX_DECOMPRESSED_BYTES
  } = require('../batch/batchCompressor');

  // 20 MiB of zeros deflates to ~20 KB, far above the 10 MiB output cap.
  const bomb = () => zlib.deflateSync(Buffer.alloc(20 * 1024 * 1024));

  // Bypasses compressBatchSwaps' own validation to build an oversized payload.
  const oversized = () =>
    zlib.deflateSync(
      Buffer.from(
        JSON.stringify(
          Array.from({ length: MAX_BATCH_SIZE + 1 }, (_, i) => swap(`o${i}`))
        )
      )
    );

  test('small compressed bomb is rejected by the output limit', () => {
    const compressed = bomb();
    expect(compressed.length).toBeLessThan(MAX_DECOMPRESSED_BYTES / 100);
    expect(() => decompressBatchSwaps(compressed)).toThrow(RangeError);
    expect(() => decompressBatchSwaps(compressed)).toThrow(/exceeds/);
  });

  test('async: compressed bomb is rejected by the output limit', async () => {
    await expect(decompressBatchSwapsAsync(bomb())).rejects.toThrow(RangeError);
  });

  test('oversized array (MAX_BATCH_SIZE + 1) is rejected', () => {
    expect(() => decompressBatchSwaps(oversized())).toThrow(RangeError);
  });

  test('async: oversized array is rejected', async () => {
    await expect(decompressBatchSwapsAsync(oversized())).rejects.toThrow(
      RangeError
    );
  });

  test('a non-array payload is still rejected', () => {
    const compressed = zlib.deflateSync(Buffer.from('{"a":1}'));
    expect(() => decompressBatchSwaps(compressed)).toThrow('not an array');
  });
});
