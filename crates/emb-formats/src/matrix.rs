//! 3x3 affine matrix in row-vector convention (port of pystitch `EmbMatrix.py`).
//!
//! The arithmetic is written out exactly as in the Python (same operations in
//! the same order) so transformed coordinates are bit-identical.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EmbMatrix {
    pub m: [f64; 9],
}

impl Default for EmbMatrix {
    fn default() -> Self {
        EmbMatrix { m: Self::get_identity() }
    }
}

impl EmbMatrix {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        self.m = Self::get_identity();
    }

    pub fn inverse(&mut self) {
        let m = self.m;
        let m48s75 = m[4] * m[8] - m[7] * m[5];
        let m38s56 = m[5] * m[6] - m[3] * m[8];
        let m37s46 = m[3] * m[7] - m[4] * m[6];
        let det = m[0] * m48s75 + m[1] * m38s56 + m[2] * m37s46;
        let inverse_det = 1.0 / det;
        self.m = [
            m48s75 * inverse_det,
            (m[2] * m[7] - m[1] * m[8]) * inverse_det,
            (m[1] * m[5] - m[2] * m[4]) * inverse_det,
            m38s56 * inverse_det,
            (m[0] * m[8] - m[2] * m[6]) * inverse_det,
            (m[3] * m[2] - m[0] * m[5]) * inverse_det,
            m37s46 * inverse_det,
            (m[6] * m[1] - m[0] * m[7]) * inverse_det,
            (m[0] * m[4] - m[3] * m[1]) * inverse_det,
        ];
    }

    pub fn post_scale(&mut self, sx: f64, sy: f64, x: f64, y: f64) {
        if x == 0.0 && y == 0.0 {
            self.m = Self::matrix_multiply(&self.m, &Self::get_scale(sx, sy));
        } else {
            self.post_translate(-x, -y);
            self.post_scale(sx, sy, 0.0, 0.0);
            self.post_translate(x, y);
        }
    }

    pub fn post_translate(&mut self, tx: f64, ty: f64) {
        self.m = Self::matrix_multiply(&self.m, &Self::get_translate(tx, ty));
    }

    /// `theta` in degrees.
    pub fn post_rotate(&mut self, theta: f64, x: f64, y: f64) {
        if x == 0.0 && y == 0.0 {
            self.m = Self::matrix_multiply(&self.m, &Self::get_rotate(theta));
        } else {
            self.post_translate(-x, -y);
            self.post_rotate(theta, 0.0, 0.0);
            self.post_translate(x, y);
        }
    }

    pub fn pre_scale(&mut self, sx: f64, sy: f64) {
        self.m = Self::matrix_multiply(&Self::get_scale(sx, sy), &self.m);
    }

    pub fn pre_translate(&mut self, tx: f64, ty: f64) {
        self.m = Self::matrix_multiply(&Self::get_translate(tx, ty), &self.m);
    }

    pub fn pre_rotate(&mut self, theta: f64) {
        self.m = Self::matrix_multiply(&Self::get_rotate(theta), &self.m);
    }

    #[inline]
    pub fn point_in_matrix_space(&self, x: f64, y: f64) -> (f64, f64) {
        let m = &self.m;
        (x * m[0] + y * m[3] + 1.0 * m[6], x * m[1] + y * m[4] + 1.0 * m[7])
    }

    pub fn get_identity() -> [f64; 9] {
        [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]
    }

    pub fn get_scale(sx: f64, sy: f64) -> [f64; 9] {
        [sx, 0.0, 0.0, 0.0, sy, 0.0, 0.0, 0.0, 1.0]
    }

    pub fn get_translate(tx: f64, ty: f64) -> [f64; 9] {
        [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, tx, ty, 1.0]
    }

    pub fn get_rotate(theta: f64) -> [f64; 9] {
        let tau = std::f64::consts::PI * 2.0;
        let theta = theta * (tau / 360.0);
        let ct = theta.cos();
        let st = theta.sin();
        [ct, st, 0.0, -st, ct, 0.0, 0.0, 0.0, 1.0]
    }

    pub fn matrix_multiply(m0: &[f64; 9], m1: &[f64; 9]) -> [f64; 9] {
        [
            m0[0] * m1[0] + m0[1] * m1[3] + m0[2] * m1[6],
            m0[0] * m1[1] + m0[1] * m1[4] + m0[2] * m1[7],
            m0[0] * m1[2] + m0[1] * m1[5] + m0[2] * m1[8],
            m0[3] * m1[0] + m0[4] * m1[3] + m0[5] * m1[6],
            m0[3] * m1[1] + m0[4] * m1[4] + m0[5] * m1[7],
            m0[3] * m1[2] + m0[4] * m1[5] + m0[5] * m1[8],
            m0[6] * m1[0] + m0[7] * m1[3] + m0[8] * m1[6],
            m0[6] * m1[1] + m0[7] * m1[4] + m0[8] * m1[7],
            m0[6] * m1[2] + m0[7] * m1[5] + m0[8] * m1[8],
        ]
    }
}
