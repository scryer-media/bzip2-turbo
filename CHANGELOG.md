# Changelog

**Compatibility tests (2026-12-04).** Native and incremental decoding now
check the valid Huffman-table fixture from
[libbzip2-rs#154](https://github.com/trifectatechfoundation/libbzip2-rs/issues/154)
and [bzip2-rs#152](https://github.com/trifectatechfoundation/bzip2-rs/issues/152),
including the 100-byte input chunks used in
[libbzip2-rs#155](https://github.com/trifectatechfoundation/libbzip2-rs/pull/155).

## 0.2.5

- Use crc-turbo 2 for BZip2 checksums. WebAssembly builds with SIMD128 can
  now process long CRC inputs in 16-byte vectors.
- Search and shift the move-to-front alphabet in 16-byte groups after the
  first 16 entries when encoding with WebAssembly SIMD128. In Chromium 151
  on M5 Max, encoding a 4.16 MB gzip file took 276.3 ms instead of 283.0 ms
  over 21 alternating pairs. Binary and text samples were within 0.4%.
- Shift complete 16-byte groups in the WebAssembly SIMD128 decoder's
  move-to-front alphabet. Decoding the bzip2-compressed gzip sample in
  Chromium 151 on M5 Max took 136.5 ms instead of 148.3 ms over 17
  alternating pairs. Short repeated runs showed no improvement.
- Classify 32 adjacent rotations at a time in the WebAssembly SIMD128
  encoder's induced sort. In Chromium 151 on M5 Max, encoding a 4 MiB
  repeated 64 KiB block took 71.1 ms instead of 75.2 ms over 13 alternating
  pairs. A single repeated byte showed no improvement.

## 0.2.4

- Raise the crc-turbo requirement to 1.13, whose CRC-32 has accelerated tiers
  on 32-bit ARM.

## 0.2.3

- 32-bit x86 uses the byte move-to-front decoder, as x86-64 does.

## 0.2.2

- Speed up the bzip2-compatible decoders. The native reader, parallel workers,
  and incremental adapters now share one block parser and its Huffman and
  move-to-front routines. The incremental API can still suspend within a code
  and reports the exact input consumed at each block and member boundary.
- The minimum supported Rust version is 1.94, down from 1.97.1.

## 0.2.1

- With an output callback and several threads, every worker now reconstructs
  its own block's output as soon as it can, as it does without a callback,
  instead of waiting until every earlier block's output was produced. Only the
  calls are ordered: one at a time, in stream order, on a worker, before each
  chunk is queued. Output, chunk sizes, the bytes the callback sees, and where
  a damaged block, a block or stream CRC mismatch or a callback panic stops
  decoding are unchanged. Each open block still holds at most 2 MiB of output
  waiting for its call or its delivery, so `memory_usage` and
  `low_memory_usage` are unchanged.
- Add `Decoder::with_crc32_output_callback` and
  `Decoder::with_low_memory_crc32_output_callback`. The callback receives each
  chunk with its CRC-32 (ISO-HDLC), taken by the worker that reconstructed the
  chunk, so a consumer that folds per-chunk checksums computes none in the
  ordered calls. It returns `io::Result<()>`: an error stops decoding at that
  chunk, which is neither delivered nor followed by any further call.

## 0.2.0

- Decode with every thread of the budget. `Decoder::with_threads(reader, N)`
  with N above one now runs N block workers (budgets clamp to 1..=64;
  WebAssembly stays single-threaded) instead of at most one reconstruction
  worker. The calling thread reads input in 1 MiB chunks and scans every bit
  offset for the block magic; workers decode each candidate speculatively
  (entropy decode, inverse BWT, output), and an in-order chain keeps a
  candidate only where the previous block, stream trailer and any next stream
  header end, discarding magics that occur inside block data. Output order,
  concatenated streams, randomised blocks, block and stream CRCs and the
  error-not-panic behaviour are unchanged.
- Bound multithreaded decoder memory by the budget: N workers, at most 2N open
  blocks holding at most 2 MiB of undelivered output each, and input read no
  further than a fixed window past the oldest block still needed.
  `memory_usage` and `low_memory_usage` grow linearly with N and report this
  bound; multithreaded workers use the compact inverse-BWT table on every
  platform, so on macOS ARM64 `memory_usage(N)` equals `low_memory_usage(N)`
  for N above one. A block encoded beyond a worker's 1.25 MiB lookahead, which
  ordinary encoders never produce, is decoded serially from there on. At
  N = 16 on macOS ARM64 the bound is 305.5 MiB.
- With an output callback and several threads, workers call it one chunk at a
  time in stream order. Dropping or `into_inner` cancels and joins every
  worker.
- Encode the two halves of a recursive optimisation trial (two passes by
  default at levels 7 and 8, or any explicit `passes` above one) on a spare
  thread of the encoder's budget while the encoder drains its last blocks
  (`finish`, `flush`, `flush_block`) and fewer blocks than threads are in
  flight. Output bytes are unchanged.
- Sort each block's rotations with a cyclic induced sorter (SA-IS class,
  written for rotations: no sentinel and no doubled input). A block is
  primitive when it is not a repetition of a shorter string; a primitive
  block has exactly one rotation order, so the BWT and origin, and therefore
  the output bytes, equal the previous sorter's. Blocks below 2,048 bytes and
  repetitions keep the previous sorter. The two sorters share one buffer, so
  sort memory is the larger of their needs: at a 900,000-byte block about
  7.5 MB on macOS ARM64 and 8.1 MB elsewhere.
- Level 9 now runs one optimisation pass by default instead of seven, so its
  default output equals level 5's. Any pass count above one also runs 7-Zip's
  Huffman table optimisation, which made level 9 about four times slower than
  `lbzip2 -9`. `EncoderOptions { passes: Some(7), .. }` keeps the previous
  level-9 output, which is 7-Zip's level 9 byte for byte; the new default
  matches 7-Zip's `-mx=9 -mpass=1`. Measured on an Apple M5 Max:

  | Bytes | 1 pass (new default) | 2 passes | 7 passes (old default) | `lbzip2 -9` | `bzip2 -9` |
  |---|---:|---:|---:|---:|---:|
  | 256 MiB JSON | 37,924,470 | 37,919,682 | 37,919,682 | 38,092,338 | 37,924,937 |
  | 96 MiB build binaries | 40,497,139 | 40,146,131 | 39,575,538 | 40,326,306 | 40,499,587 |

  One pass grows the binaries by 2.3% over seven and leaves them 0.4% larger
  than `lbzip2 -9`; JSON grows by 0.01% and stays smaller than both.
- `EncoderOptions::threads` now counts compression threads. With N above one
  the encoder starts up to N workers as blocks arrive, and the calling thread
  only reads input, run-length encodes it into blocks and writes the encoded
  blocks in order; it no longer encodes blocks itself, so at most N threads
  encode at once. This is how `Decoder::with_threads` and `lbzip2 -n N` count.
  One thread still encodes every block on the calling thread. Output bytes
  are unchanged.
- Encoder scratch (sort, entropy and trial buffers) now belongs to threads:
  each worker and each lent helper owns one, as does the calling thread of a
  one-thread encoder. A block slot keeps only its input and its encoded
  output, and up to four slots per worker may be open, so workers keep
  running while an earlier block finishes. Output bytes are unchanged.

## 0.1.1

- Decode native parser Huffman symbols with 7-Zip's `CDecoder` structure: one
  20-bit window, a 9-bit direct table for short codes and per-length code limits
  for longer codes, with no bit-serial reads. Incomplete and oversubscribed
  trees keep their existing acceptance and rejection, and decoded bytes are
  unchanged.
- Scatter inverse-BWT links through a per-block table of bucket counter
  references, two positions per step, so each counter is addressed through one
  register as in 7-Zip's `DecodeBlock1`; x86-64 level 5 and 9 text decoding
  comes within 2 percent of 7zz on the measured Intel host.
- Lay out the Linux AArch64 MTF carry loop as GCC lays out 7-Zip's
  `ReadBlock2` loop, two words per iteration with an exit test after each;
  film streams decode 1 to 3 percent faster on Graviton3, bytes unchanged.
- On Linux AArch64, refill the bit reservoir as `ReadBlock2` does, up to
  three bytes each behind its own test, on blocks whose Huffman tables average
  at least 6 expected bits per code, instead of one word when it runs low.
  The word refill's branch mispredicted on such high-entropy blocks there;
  film now decodes within 1 to 2 percent of 7zz at one thread on Graviton3
  and ahead at two, and the text cases, which keep the word refill, 1 to 4
  percent ahead. x86-64 keeps the word refill, which measured faster on it.
- Remove per-byte bounds-check branches from the inverse-BWT link scatter and
  paired successor pass with safe, branch-free index clamping.
- Queue each parsed block for the decoder's reconstruction worker while it
  still reconstructs the previous block, matching 7-Zip's parser run-ahead.
- Back every streaming `Decoder` TT and last column (the compatibility API's
  TT only) on Linux x86-64/AArch64 with whole 2 MiB pages advised for
  transparent huge pages, as 7-Zip's `BigAlloc` does, mapped with anonymous
  `mmap`/`munmap` independently of the process allocator and faulted in lazily
  without a pre-fill, size the TT once at the declared block limit and recycle
  at most two last columns; the Linux single-threaded compact estimate is now
  8 MiB. `Vec`-backed TT and column storage zero-fills only growth past the
  largest length it has held.
- Benchmark harness: decode is measured only at 1 and 2 threads, matching the
  native decoder's two-thread cap; higher budgets still measure encoding and are
  recorded as skipped decode scenarios. `legacy-compare` applies the same
  cap to its decode timings while still checking bytes at every thread count.
- Add contributor rules for version-bump PRs: every code change bumps the
  version, `Cargo.lock` and changelog in the same PR, sized by
  `cargo semver-checks`, under a released `## <version>` heading.
- Present the README benchmarks as separate encode and decode tables per
  platform, narrow enough for crates.io, with MiB/s in the header, and show
  the serial `bzip2` references at every thread budget instead of only at 1T.
- Build tests at `opt-level = 1`: the native test suite runs in about 7 s
  instead of 60 s, with debug assertions and overflow checks still on.

## 0.1.0

- Extract the 7-Zip BZip2 port into an independent library with retained LGPL
  provenance and crc-turbo checksums.
- Preserve bounded native single-threaded and multithreaded encoding/decoding,
  compact memory selection, callbacks and explicit 7-Zip settings.
- Add bzip2 0.6.1-compatible streaming and low-level APIs with documented backend
  tuning and memory differences; retain MIT adapter notices.
- Add independent conformance, compatibility, fuzz, privacy, secret-scanning,
  platform CI and benchmark tooling.
- Improve encoder table pricing and block-sort partition scans while preserving
  reference output bytes.
- Reduce native decoder parsing and output-storage work, reuse bounded parser
  scratch, and retain source-faithful Linux ARM64 MTF traversal.
- Add reproducible JSON, logs, repeated-text, media and executable fixtures, plus
  corrected codec-process RSS accounting and verified four-way benchmarks.
- Preserve measured baselines and remaining gaps without claiming complete parity.
