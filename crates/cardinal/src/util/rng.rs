use rand::{Rng, SeedableRng};
use rand_pcg::Pcg64;

#[derive(Clone)]
pub struct GameRng {
    rng: Pcg64,
}

impl GameRng {
    pub fn new(seed: u64) -> Self {
        Self {
            rng: Pcg64::seed_from_u64(seed),
        }
    }

    pub fn generate<T>(&mut self) -> T
    where
        rand::distributions::Standard: rand::distributions::Distribution<T>,
    {
        self.rng.r#gen()
    }

    pub fn shuffle<T>(&mut self, values: &mut [T]) {
        for i in (1..values.len()).rev() {
            let j = self.generate::<u32>() as usize % (i + 1);
            values.swap(i, j);
        }
    }
}
