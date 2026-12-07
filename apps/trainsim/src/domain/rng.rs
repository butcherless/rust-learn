//! Un generador pseudoaleatorio propio con semilla (IMP-09): SplitMix64, de Steele, Lea y Flood
//! (2014), el que usa `java.util.SplittableRandom`. La misma semilla da la misma secuencia en
//! cualquier versión de las dependencias.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SplitMix64(u64);

impl SplitMix64 {
    pub fn new(seed: u64) -> SplitMix64 {
        SplitMix64(seed)
    }

    /// El siguiente valor y el generador avanzado.
    pub fn next(self) -> (SplitMix64, u64) {
        let state = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let z = (state ^ (state >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        (SplitMix64(state), z ^ (z >> 31))
    }

    /// Un índice en `0..n`; el sesgo del módulo es despreciable para n pequeños.
    pub fn below(self, n: usize) -> (SplitMix64, usize) {
        let (next, value) = self.next();
        (next, (value % n.max(1) as u64) as usize)
    }

    /// Un número en `[0, 1)`.
    pub fn unit(self) -> (SplitMix64, f64) {
        let (next, value) = self.next();
        (next, (value >> 11) as f64 / (1_u64 << 53) as f64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imp_09_the_same_seed_gives_the_same_sequence() {
        // Los primeros valores de SplitMix64 con semilla 0 son los de la implementación de
        // referencia.
        let (rng, first) = SplitMix64::new(0).next();
        let (_, second) = rng.next();
        assert_eq!(first, 0xE220_A839_7B1D_CDAF);
        assert_eq!(second, 0x6E78_9E6A_A1B9_65F4);
        let (_, i) = SplitMix64::new(42).below(7);
        assert!(i < 7);
        let (_, u) = SplitMix64::new(42).unit();
        assert!((0.0..1.0).contains(&u));
    }
}
