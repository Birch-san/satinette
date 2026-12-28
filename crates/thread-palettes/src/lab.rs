//! The colour arithmetic Ink/Stitch gets from `colormath2`:
//! `convert_color(sRGBColor(r, g, b, is_upscaled=True), LabColor)` and
//! `delta_e_cie1994(color1, color2, K_L=2)`.
//!
//! Written from the published colormath formulas (the library itself is not
//! vendored) and checked against the reference Ink/Stitch build through the
//! oracle fixtures in `tests/`. Operation order follows colormath so that
//! results agree to the last bit wherever libm does.

/// CIE L*a*b* (D65, 2 degree observer), as `colormath2.color_objects.LabColor`.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Lab {
    pub l: f64,
    pub a: f64,
    pub b: f64,
}

/// `color_constants.CIE_E`
const CIE_E: f64 = 216.0 / 24389.0;

/// colormath's sRGB `rgb_to_xyz` matrix (rounded constants, as upstream).
const RGB_TO_XYZ: [[f64; 3]; 3] = [
    [0.412424, 0.357579, 0.180464],
    [0.212656, 0.715158, 0.0721856],
    [0.0193324, 0.119193, 0.950444],
];

/// colormath's D65 / 2 degree observer white point.
const D65: [f64; 3] = [0.95047, 1.00000, 1.08883];

/// `convert_color(sRGBColor(r, g, b, is_upscaled=True), LabColor)`.
///
/// Path: sRGB -> (inverse companding) -> XYZ in the RGB space's native
/// illuminant D65 (no chromatic adaptation, since `target_illuminant`
/// defaults to the native one) -> Lab relative to D65.
pub fn srgb_to_lab(r: u8, g: u8, b: u8) -> Lab {
    // sRGBColor(is_upscaled=True): channel / 255.0
    let lin = |c: u8| {
        let v = f64::from(c) / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    let (lr, lg, lb) = (lin(r), lin(g), lin(b));
    // apply_RGB_matrix: numpy.dot(matrix, vector), then clamp at 0.
    let dot = |m: &[f64; 3]| (m[0] * lr + m[1] * lg + m[2] * lb).max(0.0);
    let xyz = [dot(&RGB_TO_XYZ[0]), dot(&RGB_TO_XYZ[1]), dot(&RGB_TO_XYZ[2])];

    // XYZ_to_Lab
    let f = |v: f64, white: f64| {
        let t = v / white;
        if t > CIE_E {
            t.powf(1.0 / 3.0)
        } else {
            (7.787 * t) + (16.0 / 116.0)
        }
    };
    let (tx, ty, tz) = (f(xyz[0], D65[0]), f(xyz[1], D65[1]), f(xyz[2], D65[2]));
    Lab { l: (116.0 * ty) - 16.0, a: 500.0 * (tx - ty), b: 200.0 * (ty - tz) }
}

/// `colormath2.color_diff.delta_e_cie1994(color1, color2, K_L=k_l)` with the
/// remaining defaults `K_C=1, K_H=1, K_1=0.045, K_2=0.015`.
///
/// The formula is not symmetric: `color1` is the reference whose chroma
/// scales S_C and S_H. Ink/Stitch passes the palette thread as `color1` and
/// the colour being looked up as `color2`.
pub fn delta_e_cie1994(color1: Lab, color2: Lab, k_l: f64) -> f64 {
    const K_C: f64 = 1.0;
    const K_H: f64 = 1.0;
    const K_1: f64 = 0.045;
    const K_2: f64 = 0.015;

    let c_1 = (color1.a * color1.a + color1.b * color1.b).sqrt();
    let c_2 = (color2.a * color2.a + color2.b * color2.b).sqrt();

    let delta_l = color1.l - color2.l;
    let delta_a = color1.a - color2.a;
    let delta_b = color1.b - color2.b;
    let delta_c = c_1 - c_2;

    // numpy.sum(power([dC, da, db], 2) * [-1, 1, 1])
    let delta_h_sq = -(delta_c * delta_c) + delta_a * delta_a + delta_b * delta_b;
    let delta_h = delta_h_sq.max(0.0).sqrt();

    let s_l = 1.0;
    let s_c = 1.0 + K_1 * c_1;
    let s_h = 1.0 + K_2 * c_1;

    let l = delta_l / (k_l * s_l);
    let c = delta_c / (K_C * s_c);
    let h = delta_h / (K_H * s_h);
    (l * l + c * c + h * h).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn white_and_black() {
        let w = srgb_to_lab(255, 255, 255);
        assert!((w.l - 100.0).abs() < 1e-2, "{w:?}");
        assert!(w.a.abs() < 1e-2 && w.b.abs() < 2e-2, "{w:?}");
        let k = srgb_to_lab(0, 0, 0);
        assert_eq!(k, Lab { l: 0.0, a: 0.0, b: 0.0 });
        assert_eq!(delta_e_cie1994(w, w, 2.0), 0.0);
        // K_L = 2 halves the lightness term.
        assert!((delta_e_cie1994(k, w, 2.0) - w.l / 2.0).abs() < 1e-2);
    }

    #[test]
    fn asymmetric() {
        let a = srgb_to_lab(200, 30, 40);
        let b = srgb_to_lab(120, 120, 130);
        assert!(delta_e_cie1994(a, b, 2.0) != delta_e_cie1994(b, a, 2.0));
    }
}
