//! Her life, platform independent: game dialogue (lines, the dialogue graph, her memory), timefit, mood.
//! Ports dialogue.js, timefit.js, the line/voice parts of life.js and alive.js. Tested headless with a fixed clock.
pub mod dialogue;
pub mod i18n;
pub mod lines;
pub mod mood;
pub mod timefit;

/// A tiny xorshift64* RNG: variety only, no crypto. Seedable for tests.
pub struct Rng(pub u64);
impl Rng {
    pub fn f(&mut self) -> f64 {
        self.0 ^= self.0 >> 12; self.0 ^= self.0 << 25; self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545F4914F6CDD1D) >> 11) as f64 / (1u64 << 53) as f64
    }
    pub fn pick<'a, T>(&mut self, a: &'a [T]) -> Option<&'a T> { if a.is_empty() { None } else { a.get((self.f() * a.len() as f64) as usize % a.len()) } }
}
