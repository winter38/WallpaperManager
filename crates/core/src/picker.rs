//! Order without repeats (section 8.1). All N files are visited in random order, each exactly once
//! per cycle. The permutation is not stored: it is a 4-round Feistel network on the domain
//! `[0, 2^k)`, and values beyond N are skipped. Memory and `state.json` hold only the key and position.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Cycle {
    pub key: u64,
    pub pos: u64,
    pub n: u64,
}

impl Cycle {
    pub fn new(n: u64) -> Cycle {
        Cycle { key: random_key(), pos: 0, n }
    }

    /// An even number of bits k with 2^k ≥ n. Even, so that the halves of the network are equal;
    /// the domain is then at most four times larger than n, with fewer than four skips on average.
    fn half_bits(&self) -> u32 {
        let mut k = 64 - self.n.saturating_sub(1).leading_zeros();
        k = k.max(2);
        if k % 2 == 1 {
            k += 1;
        }
        k / 2
    }

    fn domain(&self) -> u64 {
        1u64 << (self.half_bits() * 2)
    }

    pub fn permute(&self, x: u64) -> u64 {
        let half = self.half_bits();
        let mask = (1u64 << half) - 1;
        let (mut l, mut r) = (x >> half, x & mask);
        for round in 0..4u64 {
            let f = mix(r ^ self.key.rotate_left((round * 16) as u32) ^ round.wrapping_mul(0x9E37_79B9_7F4A_7C15)) & mask;
            (l, r) = (r, l ^ f);
        }
        (l << half) | r
    }

    /// The next file number. When the cycle ends, a new one starts with a new key.
    /// Returns the number and whether this call started a new cycle.
    pub fn next(&mut self) -> Option<(u64, bool)> {
        if self.n == 0 {
            return None;
        }
        let mut restarted = false;
        loop {
            if self.pos >= self.domain() {
                self.key = random_key();
                self.pos = 0;
                restarted = true;
            }
            let x = self.permute(self.pos);
            self.pos += 1;
            if x < self.n {
                return Some((x, restarted));
            }
        }
    }

    /// How many files this cycle has already shown (an estimate for the UI).
    pub fn shown(&self) -> u64 {
        if self.domain() == 0 { 0 } else { (self.pos as u128 * self.n as u128 / self.domain() as u128) as u64 }
    }
}

fn mix(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

pub fn random_key() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos());
    mix(h.finish())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn permutation_is_bijection() {
        for n in [1u64, 2, 3, 7, 100, 1000, 4097] {
            let c = Cycle { key: 0xDEAD_BEEF, pos: 0, n };
            let d = c.domain();
            let set: HashSet<u64> = (0..d).map(|x| c.permute(x)).collect();
            assert_eq!(set.len() as u64, d, "n = {n}");
        }
    }

    #[test]
    fn full_cycle_has_no_repeats() {
        let mut c = Cycle::new(1_000_003);
        let mut seen = HashSet::new();
        for _ in 0..1_000_003 {
            let (x, restarted) = c.next().unwrap();
            assert!(!restarted);
            assert!(seen.insert(x));
        }
        let (_, restarted) = c.next().unwrap();
        assert!(restarted);
    }

    #[test]
    fn resume_continues_same_order() {
        let mut a = Cycle::new(5000);
        for _ in 0..123 {
            a.next();
        }
        let mut b = Cycle { key: a.key, pos: a.pos, n: a.n };
        for _ in 0..100 {
            assert_eq!(a.next(), b.next());
        }
    }
}
