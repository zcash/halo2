"""Compute the ZIP 2005 qsk, qk and qsk-derived rivk_ext from its formulas.

The script uses hashlib's BLAKE2b and its own single-chunk BLAKE3, so the
values do not depend on the Rust crate. `matches_independent_qsk_vectors` in
`src/recovery/mod.rs` pins them. Each input is sk with the ak and nk encodings
of its full viewing key. These are not official test vectors.

    python3 crates/ironwood-fri/tests/zip2005_qsk_vectors.py
"""
import hashlib

IV = [0x6A09E667, 0xBB67AE85, 0x3C6EF372, 0xA54FF53A, 0x510E527F, 0x9B05688C, 0x1F83D9AB, 0x5BE0CD19]
PERM = [2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8]
CHUNK_START, CHUNK_END, ROOT, DERIVE_KEY_CONTEXT, DERIVE_KEY_MATERIAL = 1, 2, 8, 32, 64
M = 0xFFFFFFFF

def rotr(x, n): return ((x >> n) | (x << (32 - n))) & M

def g(s, a, b, c, d, mx, my):
    s[a] = (s[a] + s[b] + mx) & M; s[d] = rotr(s[d] ^ s[a], 16)
    s[c] = (s[c] + s[d]) & M;      s[b] = rotr(s[b] ^ s[c], 12)
    s[a] = (s[a] + s[b] + my) & M; s[d] = rotr(s[d] ^ s[a], 8)
    s[c] = (s[c] + s[d]) & M;      s[b] = rotr(s[b] ^ s[c], 7)

def compress(cv, block, counter, block_len, flags):
    m = [int.from_bytes(block[4 * i:4 * i + 4], "little") for i in range(16)]
    s = cv[:] + IV[:4] + [counter & M, counter >> 32, block_len, flags]
    for r in range(7):
        g(s, 0, 4, 8, 12, m[0], m[1]);  g(s, 1, 5, 9, 13, m[2], m[3])
        g(s, 2, 6, 10, 14, m[4], m[5]); g(s, 3, 7, 11, 15, m[6], m[7])
        g(s, 0, 5, 10, 15, m[8], m[9]); g(s, 1, 6, 11, 12, m[10], m[11])
        g(s, 2, 7, 8, 13, m[12], m[13]); g(s, 3, 4, 9, 14, m[14], m[15])
        m = [m[i] for i in PERM]
    return [s[i] ^ s[i + 8] for i in range(8)] + [s[i + 8] ^ cv[i] for i in range(8)]

def one_chunk(key_words, data, flags):
    assert len(data) <= 1024
    blocks = [data[i:i + 64] for i in range(0, len(data), 64)] or [b""]
    cv = key_words[:]
    for i, block in enumerate(blocks):
        f = flags | (CHUNK_START if i == 0 else 0)
        last = i == len(blocks) - 1
        if last: f |= CHUNK_END | ROOT
        out = compress(cv, block.ljust(64, b"\0"), 0, len(block), f)
        if last: return b"".join(w.to_bytes(4, "little") for w in out[:8])
        cv = out[:8]

def blake3(data): return one_chunk(IV, data, 0)

def derive_key(context, material):
    ck = one_chunk(IV, context.encode(), DERIVE_KEY_CONTEXT)
    words = [int.from_bytes(ck[4 * i:4 * i + 4], "little") for i in range(8)]
    return one_chunk(words, material, DERIVE_KEY_MATERIAL)

# Published BLAKE3 test values for the primitive itself.
assert blake3(b"").hex() == "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262"
assert blake3(b"abc").hex() == "6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85"
CONTEXT = "BLAKE3 2019-12-27 16:29:52 test vectors context"
assert derive_key(CONTEXT, b"").hex() == "2cc39783c223154fea8dfb7c1b1660f2ac2dcbd1c1de8277b0b0dd39b7e50d7d"

R_P = 0x40000000000000000000000000000000224698fc0994a8dd8c46eb2100000001

def prf_expand(key, t):
    return hashlib.blake2b(key + t, digest_size=64, person=b"Zcash_ExpandSeed").digest()

def vectors(sk, ak, nk):
    qsk = prf_expand(sk, b"\x0c")[:32]                       # H^qsk(sk) = truncate_32(PRF^expand_sk([0x0C]))
    qk = derive_key("Zcash ZIP 2005 qk-derivation v1", qsk)  # H^qk(qsk)
    wide = prf_expand(qk, b"\x0d" + ak + nk)                 # PRF^expand_qk([0x0D] || ak || nk)
    rivk = (int.from_bytes(wide, "little") % R_P).to_bytes(32, "little")  # ToScalar
    return qsk, qk, rivk

for sk, ak, nk in [
    ("2a" * 32, "c605c0eb00d6bb40b6d058a7308f85883a9b589feb7c4d07265951d415fb1e34", "18c5cd0dcf61488eec0ce2981deaa3343f36606137da78739171664d4dde5e37"),
    ("5c" * 32, "a4aa0f7b2546093acba70eb72a3c7944127d21476aa852bff8898a66cd0b1801", "8a6d15ef17f62d4cdbffb0fb4835c7a320103b5ff00cf427332e511d5f586207"),
    ("91" * 32, "e797dab0c3df9ac28945875859f6b95039a9a31521a04fa4b5b95a79aca5e327", "91e75d4031b7db76371a68a78026e205c8e6406e73775f84461423945f5fb715"),
]:
    qsk, qk, rivk = vectors(bytes.fromhex(sk), bytes.fromhex(ak), bytes.fromhex(nk))
    print(sk, ak, nk, qsk.hex(), qk.hex(), rivk.hex(), sep="\n", end="\n\n")
