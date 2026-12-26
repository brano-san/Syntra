pub fn landscape() -> Vec<u8> {
    let mut pixels = Vec::with_capacity(640 * 480 * 4);
    let mix = |a: [f32; 3], b: [f32; 3], t: f32| -> [f32; 3] { std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t.clamp(0., 1.)) };
    let mut noise = 7u32;
    for row in 0..480 {
        for col in 0..640 {
            let (x, y) = (col as f32 / 640., row as f32 / 480.);
            noise = noise.wrapping_mul(1664525).wrapping_add(1013904223);
            let grain = (noise >> 24) as f32 / 255. - 0.5;
            let sun = ((x - 0.64) * 1.333).hypot(y - 0.31);
            let mut c = mix([91., 145., 159.], [255., 181., 116.], y * 1.9);
            c = mix(c, [255., 248., 185.], (0.22 - sun).max(0.) * 2.);
            if sun < 0.097 {
                c = [255., 244., 192.];
            }
            for (i, color) in [[152., 112., 124.], [89., 100., 131.], [45., 87., 111.], [16., 63., 76.]].into_iter().enumerate() {
                let n = i as f32;
                let ridge = 0.39 + n * 0.085 + 0.12 * (x * 6. + n * 1.8).sin() + 0.031 * (x * 25. + n * 7.).cos() + 0.014 * (x * 57.).sin() + 0.004 * (x * 183.).cos();
                if y >= ridge {
                    c = color;
                }
            }
            if y > 0.72 {
                c = mix([193., 173., 151.], [26., 82., 104.], (y - 0.72) * 3.);
                let ripple = (y * 365. + x * 14.).sin();
                if (x - 0.64 + 0.032 * ripple).abs() < 0.08 && ripple + grain > 0.1 {
                    c = [255., 207., 132.];
                }
                if y > 0.80 + x * 0.44 + 0.011 * (x * 87.).cos() || y > 0.85 + (1. - x) * 0.82 {
                    c = [10., 46., 58.];
                }
            }
            pixels.extend(c.map(|v| (v + grain * 12.) as u8));
            pixels.push(255);
        }
    }
    pixels
}
