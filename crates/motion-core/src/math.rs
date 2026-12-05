const LN2_F32: f32 = core::f32::consts::LN_2;
const INV_LN2_F32: f32 = core::f32::consts::LOG2_E;
const PI_F32: f32 = core::f32::consts::PI;
const TWO_PI_F32: f32 = core::f32::consts::TAU;
const HALF_PI_F32: f32 = core::f32::consts::FRAC_PI_2;

#[inline]
pub fn det_exp_f32(x: f32) -> f32 {
    if !x.is_finite() {
        return if x.is_nan() {
            f32::NAN
        } else if x > 0.0 {
            f32::INFINITY
        } else {
            0.0
        };
    }
    if x <= -87.0 {
        return 0.0;
    }
    if x >= 88.0 {
        return f32::INFINITY;
    }

    let kf = (x * INV_LN2_F32).round();
    let k = kf as i32;
    let r = x - kf * LN2_F32;

    let poly = 1.0
        + r * (1.0
            + r * (0.5
                + r * (0.166_666_67
                    + r * (0.041_666_668 + r * (0.008_333_334 + r * 0.001_388_889)))));

    let exp_bits = ((k + 127) as u32) << 23;
    let scale = f32::from_bits(exp_bits);
    poly * scale
}

#[inline]
pub fn det_cos_sin_f32(x: f32) -> (f32, f32) {
    if !x.is_finite() {
        return (f32::NAN, f32::NAN);
    }

    let turns = (x / TWO_PI_F32).round();
    let mut r = x - turns * TWO_PI_F32;
    let mut cos_sign = 1.0_f32;
    if r > HALF_PI_F32 {
        r = PI_F32 - r;
        cos_sign = -1.0;
    } else if r < -HALF_PI_F32 {
        r = -PI_F32 - r;
        cos_sign = -1.0;
    }

    let r2 = r * r;
    let sin_v = r
        * (1.0
            + r2 * (-0.166_666_67
                + r2 * (0.008_333_334 + r2 * (-0.000_198_412_7 + r2 * 2.755_731_9e-6))));
    let cos_v = cos_sign
        * (1.0 + r2 * (-0.5 + r2 * (0.041_666_668 + r2 * (-0.001_388_889 + r2 * 2.480_158_7e-5))));
    (cos_v, sin_v)
}

#[inline]
pub fn smoothstep_f32(t: f32) -> f32 {
    let c = t.clamp(0.0, 1.0);
    c * c * (3.0 - 2.0 * c)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpringParams {
    pub stiffness: f32,
    pub damping: f32,
}

impl Default for SpringParams {
    fn default() -> Self {
        Self {
            stiffness: 676.0,
            damping: 52.0,
        }
    }
}

impl SpringParams {
    pub fn from_smoothness(smoothness: f32) -> Self {
        let s = smoothness.clamp(0.0, 1.0);

        let omega = 45.0 - s * 35.0;
        Self {
            stiffness: omega * omega,
            damping: 2.0 * omega,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum AnalyticalSpringStep {
    PassThrough,
    CriticallyDamped {
        e: f32,
        wdt: f32,
        dt: f32,
        omega: f32,
    },
    Underdamped {
        e: f32,
        cos_wd: f32,
        sin_wd: f32,
        decay: f32,
        wd: f32,
        inv_wd: f32,
    },
    Overdamped {
        e1: f32,
        e2: f32,
        r1: f32,
        r2: f32,
        inv_diff: f32,
    },
}

impl AnalyticalSpringStep {
    pub fn new(stiffness: f32, damping: f32, dt: f32) -> Self {
        if !stiffness.is_finite() || stiffness <= 0.0 || dt <= 0.0 {
            return Self::PassThrough;
        }
        let omega = stiffness.sqrt();
        let safe_damping = if damping.is_finite() && damping >= 0.0 {
            damping
        } else {
            2.0 * omega
        };
        let zeta = safe_damping / (2.0 * omega);

        if (zeta - 1.0).abs() < 1e-4 {
            let wdt = omega * dt;
            Self::CriticallyDamped {
                e: det_exp_f32(-wdt),
                wdt,
                dt,
                omega,
            }
        } else if zeta < 1.0 {
            let decay = zeta * omega;
            let wd = omega * (1.0 - zeta * zeta).sqrt();
            let e = det_exp_f32(-decay * dt);
            let (cos_wd, sin_wd) = det_cos_sin_f32(wd * dt);
            Self::Underdamped {
                e,
                cos_wd,
                sin_wd,
                decay,
                wd,
                inv_wd: 1.0 / wd,
            }
        } else {
            let root = (zeta * zeta - 1.0).sqrt();
            let r1 = -omega * (zeta - root);
            let r2 = -omega * (zeta + root);
            Self::Overdamped {
                e1: det_exp_f32(r1 * dt),
                e2: det_exp_f32(r2 * dt),
                r1,
                r2,
                inv_diff: 1.0 / (r1 - r2),
            }
        }
    }

    pub fn critically_damped(omega: f32, dt: f32) -> Self {
        let w = omega.max(0.0);
        if w <= 0.0 || dt <= 0.0 {
            return Self::PassThrough;
        }
        let wdt = w * dt;
        Self::CriticallyDamped {
            e: det_exp_f32(-wdt),
            wdt,
            dt,
            omega: w,
        }
    }

    #[inline(always)]
    pub fn advance(self, pos: f32, vel: f32, target: f32) -> (f32, f32) {
        match self {
            Self::PassThrough => (target, 0.0),
            Self::CriticallyDamped { e, wdt, dt, omega } => {
                let dx = pos - target;
                let c2 = vel + omega * dx;
                let next_dx = (dx + c2 * dt) * e;
                let next_vel = (vel - c2 * wdt) * e;
                (target + next_dx, next_vel)
            }
            Self::Underdamped {
                e,
                cos_wd,
                sin_wd,
                decay,
                wd,
                inv_wd,
            } => {
                let dx = pos - target;
                let b = (vel + decay * dx) * inv_wd;
                let next_dx = e * (dx * cos_wd + b * sin_wd);
                let next_vel =
                    e * ((-decay * dx + wd * b) * cos_wd - (decay * b + wd * dx) * sin_wd);
                (target + next_dx, next_vel)
            }
            Self::Overdamped {
                e1,
                e2,
                r1,
                r2,
                inv_diff,
            } => {
                let dx = pos - target;
                let c1 = (vel - r2 * dx) * inv_diff;
                let c2 = (r1 * dx - vel) * inv_diff;
                let t1 = c1 * e1;
                let t2 = c2 * e2;
                (target + t1 + t2, c1 * r1 * e1 + c2 * r2 * e2)
            }
        }
    }
}
