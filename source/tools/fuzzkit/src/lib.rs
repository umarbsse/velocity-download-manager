//! Mutation fuzzing that runs inside `cargo test` on stable Rust.
//!
//! Each target starts from valid sample inputs (seeds) and feeds the parser
//! thousands of mutated versions: flipped and inserted bytes, deleted and
//! duplicated ranges, splices of two seeds, dictionary tokens (tags,
//! attribute names, separators), truncations and random bytes. The run is
//! deterministic for a given seed number, so a failure is reproducible; the
//! failing input is printed before the panic is re-raised.
//!
//! `VDM_FUZZ_ITERS` sets the number of inputs per target (default 3000);
//! `VDM_FUZZ_SEED` changes the random sequence (default fixed).

use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};

/// xorshift64*: tiny, deterministic, good enough for mutation choices.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.max(1))
    }
    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    pub fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next_u64() % n as u64) as usize
        }
    }
}

const INTERESTING: &[&[u8]] = &[
    b"\0",
    b"\xff",
    b"\xfe\xff",
    b"\xef\xbb\xbf",
    b"\r\n",
    b"\n",
    b"\"",
    b"'",
    b"\\",
    b"/",
    b"../",
    b"..\\",
    b"%00",
    b"%2e%2e%2f",
    b"%",
    b"&#0;",
    b"&amp;",
    b"<",
    b">",
    b"=",
    b":",
    b";",
    b",",
    b"*",
    b"?",
    b"#",
    b"$",
    b"{",
    b"}",
    b"[",
    b"]",
    b"-1",
    b"0",
    b"4294967296",
    b"18446744073709551616",
    b"9999999999999999999999",
    b"NaN",
    b"1e309",
    b"\xc3",
    b"\xed\xa0\x80",
    b"\xf0\x9f\x98",
    b"CON",
    b"aux.txt",
    b"   ",
    b"\t",
];

pub struct Fuzzer {
    rng: Rng,
    seeds: Vec<Vec<u8>>,
    dict: Vec<Vec<u8>>,
    pub iterations: usize,
}

impl Fuzzer {
    pub fn new(seeds: &[&[u8]], dict: &[&str]) -> Fuzzer {
        let iterations = std::env::var("VDM_FUZZ_ITERS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(3000);
        let seed = std::env::var("VDM_FUZZ_SEED")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(0x5EED_1234_ABCD_0001);
        Fuzzer {
            rng: Rng::new(seed),
            seeds: seeds.iter().map(|s| s.to_vec()).collect(),
            dict: dict.iter().map(|d| d.as_bytes().to_vec()).collect(),
            iterations,
        }
    }

    fn token(&mut self) -> Vec<u8> {
        if !self.dict.is_empty() && self.rng.below(2) == 0 {
            self.dict[self.rng.below(self.dict.len())].clone()
        } else {
            INTERESTING[self.rng.below(INTERESTING.len())].to_vec()
        }
    }

    /// One mutated input.
    pub fn input(&mut self) -> Vec<u8> {
        if self.seeds.is_empty() || self.rng.below(20) == 0 {
            let n = self.rng.below(512);
            return (0..n).map(|_| self.rng.next_u64() as u8).collect();
        }
        let mut v = self.seeds[self.rng.below(self.seeds.len())].clone();
        for _ in 0..1 + self.rng.below(8) {
            let len = v.len();
            match self.rng.below(9) {
                0 if len > 0 => {
                    let i = self.rng.below(len);
                    v[i] ^= 1 << self.rng.below(8);
                }
                1 => {
                    let i = self.rng.below(len + 1);
                    v.insert(i, self.rng.next_u64() as u8);
                }
                2 if len > 0 => {
                    let a = self.rng.below(len);
                    let b = (a + 1 + self.rng.below(64)).min(len);
                    v.drain(a..b);
                }
                3 if len > 0 => {
                    let a = self.rng.below(len);
                    let b = (a + 1 + self.rng.below(128)).min(len);
                    let chunk = v[a..b].to_vec();
                    let at = self.rng.below(v.len() + 1);
                    for _ in 0..1 + self.rng.below(4) {
                        v.splice(at..at, chunk.iter().copied());
                    }
                }
                4 | 5 => {
                    let t = self.token();
                    let i = self.rng.below(len + 1);
                    v.splice(i..i, t);
                }
                6 if !self.seeds.is_empty() => {
                    let other = self.seeds[self.rng.below(self.seeds.len())].clone();
                    let cut = self.rng.below(len + 1);
                    let from = self.rng.below(other.len() + 1);
                    v.truncate(cut);
                    v.extend_from_slice(&other[from..]);
                }
                7 if len > 0 => {
                    v.truncate(self.rng.below(len));
                }
                _ => {
                    let t = self.token();
                    if len > 0 {
                        let a = self.rng.below(len);
                        let b = (a + 1 + self.rng.below(8)).min(len);
                        v.splice(a..b, t);
                    } else {
                        v = t;
                    }
                }
            }
        }
        v
    }

    /// Run `f` on the seeds and then on `iterations` mutated inputs. A panic
    /// in `f` (including a failed invariant assertion) prints the input.
    pub fn run(mut self, name: &str, mut f: impl FnMut(&[u8])) {
        for input in self.seeds.clone() {
            check(name, &input, &mut f);
        }
        check(name, &[], &mut f);
        for _ in 0..self.iterations {
            let input = self.input();
            check(name, &input, &mut f);
        }
    }

    /// Like [`run`](Self::run) for parsers that take text (lossy UTF-8).
    pub fn run_str(self, name: &str, mut f: impl FnMut(&str)) {
        self.run(name, |b| f(&String::from_utf8_lossy(b)));
    }
}

fn check(name: &str, input: &[u8], f: &mut impl FnMut(&[u8])) {
    if let Err(p) = catch_unwind(AssertUnwindSafe(|| f(input))) {
        let shown: String = String::from_utf8_lossy(&input[..input.len().min(2000)])
            .escape_debug()
            .collect();
        eprintln!(
            "fuzz target {name} failed on input ({} bytes): \"{shown}\"",
            input.len()
        );
        resume_unwind(p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deterministic_and_varied() {
        let mut a = Fuzzer::new(&[b"hello world"], &["<a>"]);
        let mut b = Fuzzer::new(&[b"hello world"], &["<a>"]);
        let xs: Vec<Vec<u8>> = (0..50).map(|_| a.input()).collect();
        let ys: Vec<Vec<u8>> = (0..50).map(|_| b.input()).collect();
        assert_eq!(xs, ys);
        let distinct: std::collections::HashSet<_> = xs.iter().collect();
        assert!(distinct.len() > 40);
    }

    #[test]
    #[should_panic(expected = "boom")]
    fn failures_propagate() {
        Fuzzer::new(&[b"x"], &[]).run("t", |b| {
            if b == b"x" {
                panic!("boom")
            }
        });
    }
}
