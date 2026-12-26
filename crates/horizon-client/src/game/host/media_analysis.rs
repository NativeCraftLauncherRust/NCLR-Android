//! PCM analysis helpers for the client's streamed media API.

/// Radix-2 in-place forward FFT. The caller supplies equal-sized power-of-two arrays.
pub(super) fn fft(real: &mut [f64], imaginary: &mut [f64]) {
    let len = real.len();
    if len < 2 || !len.is_power_of_two() || imaginary.len() != len {
        return;
    }
    let mut reversed = 0usize;
    for index in 1..len {
        let mut bit = len >> 1;
        while reversed & bit != 0 {
            reversed ^= bit;
            bit >>= 1;
        }
        reversed ^= bit;
        if index < reversed {
            real.swap(index, reversed);
            imaginary.swap(index, reversed);
        }
    }
    let mut width = 2;
    while width <= len {
        let angle = -std::f64::consts::TAU / width as f64;
        let step_real = angle.cos();
        let step_imaginary = angle.sin();
        for start in (0..len).step_by(width) {
            let mut factor_real = 1.0;
            let mut factor_imaginary = 0.0;
            for offset in 0..width / 2 {
                let even = start + offset;
                let odd = even + width / 2;
                let product_real = factor_real * real[odd] - factor_imaginary * imaginary[odd];
                let product_imaginary = factor_real * imaginary[odd] + factor_imaginary * real[odd];
                real[odd] = real[even] - product_real;
                imaginary[odd] = imaginary[even] - product_imaginary;
                real[even] += product_real;
                imaginary[even] += product_imaginary;
                let next_real = factor_real * step_real - factor_imaginary * step_imaginary;
                factor_imaginary = factor_real * step_imaginary + factor_imaginary * step_real;
                factor_real = next_real;
            }
        }
        width *= 2;
    }
}

#[cfg(test)]
mod tests {
    use super::fft;
    use std::f64::consts::TAU;

    #[test]
    fn fft_finds_a_tone_at_its_bin() {
        let len = 1024;
        let target = 64;
        let mut real: Vec<f64> = (0..len)
            .map(|index| (TAU * target as f64 * index as f64 / len as f64).sin())
            .collect();
        let mut imaginary = vec![0.0; len];
        fft(&mut real, &mut imaginary);
        let strongest = (1..len / 2)
            .max_by(|left, right| {
                let left_magnitude = real[*left].hypot(imaginary[*left]);
                let right_magnitude = real[*right].hypot(imaginary[*right]);
                left_magnitude.total_cmp(&right_magnitude)
            })
            .unwrap();
        assert_eq!(strongest, target);
    }

    #[test]
    fn fft_runtime_scales_to_hud_polling_window() {
        let len = 1024;
        let mut real: Vec<f64> = (0..len)
            .map(|index| (TAU * 64.0 * index as f64 / len as f64).sin())
            .collect();
        let mut imaginary = vec![0.0; len];
        let started = std::time::Instant::now();
        for _ in 0..1000 {
            fft(&mut real, &mut imaginary);
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
    }
}
