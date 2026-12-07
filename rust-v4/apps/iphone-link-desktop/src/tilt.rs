//! 3D tilt of the mirrored phone: a perspective matrix for DirectComposition,
//! driven by the iPhone's motion (companion app) or by the mouse.
//!
//! DirectComposition uses row vectors (`p' = p * M`) like Direct3D, with the
//! translation in the last row. The window content is rotated about its centre,
//! scaled down a little so the corners stay inside the window, and given a
//! perspective with the eye `distance` pixels in front of the screen.

/// Largest tilt applied, in degrees, so the image stays readable and clickable.
pub const MAX_TILT_DEG: f32 = 18.0;

type M4 = [[f32; 4]; 4];

fn identity() -> M4 {
    [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]]
}

fn mul(a: &M4, b: &M4) -> M4 {
    let mut r = [[0.0f32; 4]; 4];
    for (i, row) in r.iter_mut().enumerate() {
        for (j, cell) in row.iter_mut().enumerate() {
            *cell = (0..4).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    r
}

fn translate(x: f32, y: f32) -> M4 {
    let mut m = identity();
    m[3][0] = x;
    m[3][1] = y;
    m
}

/// `yaw_deg` turns around the vertical axis (positive: right edge away from
/// the viewer), `pitch_deg` around the horizontal axis (positive: top edge away).
pub fn tilt_matrix(width: f32, height: f32, yaw_deg: f32, pitch_deg: f32) -> [f32; 16] {
    tilt_matrix_rect([0.0, 0.0, width, height], yaw_deg, pitch_deg)
}

/// Like [`tilt_matrix`], for content occupying `rect` (x, y, width, height) of
/// the window: it turns about the rect's centre and stays inside the rect.
pub fn tilt_matrix_rect(rect: [f32; 4], yaw_deg: f32, pitch_deg: f32) -> [f32; 16] {
    let [x, y, width, height] = rect;
    let (cx, cy) = (x + width / 2.0, y + height / 2.0);
    let yaw = yaw_deg.clamp(-MAX_TILT_DEG, MAX_TILT_DEG).to_radians();
    let pitch = pitch_deg.clamp(-MAX_TILT_DEG, MAX_TILT_DEG).to_radians();
    let tilt = yaw.abs().max(pitch.abs());
    // Shrink with the tilt so the nearer edge does not leave the window.
    let s = 1.0 - 0.6 * tilt.sin();
    let distance = 1.8 * width.max(height);

    let scale = [[s, 0.0, 0.0, 0.0], [0.0, s, 0.0, 0.0], [0.0, 0.0, s, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let (sy, cyw) = yaw.sin_cos();
    let rot_y = [[cyw, 0.0, -sy, 0.0], [0.0, 1.0, 0.0, 0.0], [sy, 0.0, cyw, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let (sp, cp) = pitch.sin_cos();
    let rot_x = [[1.0, 0.0, 0.0, 0.0], [0.0, cp, sp, 0.0], [0.0, -sp, cp, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let mut persp = identity();
    persp[2][3] = -1.0 / distance;

    let m = [translate(-cx, -cy), scale, rot_y, rot_x, persp, translate(cx, cy)]
        .iter()
        .fold(identity(), |acc, x| mul(&acc, x));
    let mut out = [0.0f32; 16];
    for i in 0..4 {
        out[i * 4..i * 4 + 4].copy_from_slice(&m[i]);
    }
    out
}

/// Projects a 2D point through a matrix from [`tilt_matrix`] (for tests and hit-testing).
pub fn project(m: &[f32; 16], x: f32, y: f32) -> (f32, f32) {
    let v = [x, y, 0.0, 1.0];
    let mut r = [0.0f32; 4];
    for (j, out) in r.iter_mut().enumerate() {
        *out = (0..4).map(|k| v[k] * m[k * 4 + j]).sum();
    }
    (r[0] / r[3], r[1] / r[3])
}

/// Inverse of [`project`] for points on the tilted plane: maps a window point
/// back to the untilted content, so clicks land where they appear to.
pub fn unproject(m: &[f32; 16], wx: f32, wy: f32) -> Option<(f32, f32)> {
    // For z = 0 inputs the transform is a homography on (x, y, 1):
    // [X Y W] = [x y 1] * H with H built from rows 0, 1 and 3, columns 0, 1, 3.
    let h = [
        [m[0], m[1], m[3]],
        [m[4], m[5], m[7]],
        [m[12], m[13], m[15]],
    ];
    let det = h[0][0] * (h[1][1] * h[2][2] - h[1][2] * h[2][1])
        - h[0][1] * (h[1][0] * h[2][2] - h[1][2] * h[2][0])
        + h[0][2] * (h[1][0] * h[2][1] - h[1][1] * h[2][0]);
    if det.abs() < 1e-9 {
        return None;
    }
    let inv = [
        [
            (h[1][1] * h[2][2] - h[1][2] * h[2][1]) / det,
            (h[0][2] * h[2][1] - h[0][1] * h[2][2]) / det,
            (h[0][1] * h[1][2] - h[0][2] * h[1][1]) / det,
        ],
        [
            (h[1][2] * h[2][0] - h[1][0] * h[2][2]) / det,
            (h[0][0] * h[2][2] - h[0][2] * h[2][0]) / det,
            (h[0][2] * h[1][0] - h[0][0] * h[1][2]) / det,
        ],
        [
            (h[1][0] * h[2][1] - h[1][1] * h[2][0]) / det,
            (h[0][1] * h[2][0] - h[0][0] * h[2][1]) / det,
            (h[0][0] * h[1][1] - h[0][1] * h[1][0]) / det,
        ],
    ];
    let v = [wx, wy, 1.0];
    let r: Vec<f32> = (0..3).map(|j| (0..3).map(|k| v[k] * inv[k][j]).sum()).collect();
    (r[2].abs() > 1e-9).then(|| (r[0] / r[2], r[1] / r[2]))
}

/// Smooths noisy motion input: exponential moving average with a dead zone.
#[derive(Debug, Default, Clone, Copy)]
pub struct TiltSmoother {
    yaw: f32,
    pitch: f32,
}

impl TiltSmoother {
    pub fn update(&mut self, yaw: f32, pitch: f32, alpha: f32) -> (f32, f32) {
        self.yaw += (yaw - self.yaw) * alpha;
        self.pitch += (pitch - self.pitch) * alpha;
        (self.yaw, self.pitch)
    }

    pub fn value(&self) -> (f32, f32) {
        (self.yaw, self.pitch)
    }
}

/// Phone attitude (radians, CoreMotion's reference frame) to window tilt in
/// degrees. Tilting the phone right turns the on-screen phone right, tipping
/// its top away turns the on-screen top away. `base` is the attitude captured
/// when tilt started, so the current hold position reads as flat.
pub fn attitude_to_tilt(roll: f64, pitch: f64, base: (f64, f64)) -> (f32, f32) {
    let yaw_deg = ((roll - base.0).to_degrees() * 0.8) as f32;
    let pitch_deg = ((pitch - base.1).to_degrees() * 0.8) as f32;
    (
        yaw_deg.clamp(-MAX_TILT_DEG, MAX_TILT_DEG),
        pitch_deg.clamp(-MAX_TILT_DEG, MAX_TILT_DEG),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: (f32, f32), b: (f32, f32)) -> bool {
        (a.0 - b.0).abs() < 0.05 && (a.1 - b.1).abs() < 0.05
    }

    #[test]
    fn flat_is_identity() {
        let m = tilt_matrix(400.0, 800.0, 0.0, 0.0);
        assert!(close(project(&m, 0.0, 0.0), (0.0, 0.0)));
        assert!(close(project(&m, 400.0, 800.0), (400.0, 800.0)));
    }

    #[test]
    fn centre_stays_and_far_edge_shrinks() {
        let m = tilt_matrix(400.0, 800.0, 15.0, 0.0);
        assert!(close(project(&m, 200.0, 400.0), (200.0, 400.0)));
        // Positive yaw: the right edge recedes, so it is shorter than the left.
        let (_, ry0) = project(&m, 400.0, 0.0);
        let (_, ry1) = project(&m, 400.0, 800.0);
        let (_, ly0) = project(&m, 0.0, 0.0);
        let (_, ly1) = project(&m, 0.0, 800.0);
        assert!(ry1 - ry0 < ly1 - ly0);
        // Everything stays inside the window.
        for (x, y) in [(0.0, 0.0), (400.0, 0.0), (0.0, 800.0), (400.0, 800.0)] {
            let (px, py) = project(&m, x, y);
            assert!((-1.0..=401.0).contains(&px) && (-1.0..=801.0).contains(&py), "{px},{py}");
        }
    }

    #[test]
    fn unproject_inverts_project() {
        let m = tilt_matrix(390.0, 844.0, -12.0, 9.0);
        for (x, y) in [(10.0, 20.0), (200.0, 400.0), (380.0, 830.0)] {
            let (wx, wy) = project(&m, x, y);
            assert!(close(unproject(&m, wx, wy).unwrap(), (x, y)));
        }
    }

    #[test]
    fn rect_tilt_stays_in_rect() {
        let r = [100.0, 50.0, 300.0, 600.0];
        let m = tilt_matrix_rect(r, 15.0, -10.0);
        assert!(close(project(&m, 250.0, 350.0), (250.0, 350.0)));
        for (x, y) in [(100.0, 50.0), (400.0, 50.0), (100.0, 650.0), (400.0, 650.0)] {
            let (px, py) = project(&m, x, y);
            assert!((99.0..=401.0).contains(&px) && (49.0..=651.0).contains(&py), "{px},{py}");
            assert!(close(unproject(&m, px, py).unwrap(), (x, y)));
        }
    }

    #[test]
    fn clamps_extreme_angles() {
        assert_eq!(attitude_to_tilt(3.0, -3.0, (0.0, 0.0)), (MAX_TILT_DEG, -MAX_TILT_DEG));
        let (y, p) = attitude_to_tilt(0.1, 0.1, (0.1, 0.1));
        assert!(y.abs() < 1e-6 && p.abs() < 1e-6);
    }
}
