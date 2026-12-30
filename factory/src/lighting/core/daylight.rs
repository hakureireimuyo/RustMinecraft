/// 关键帧按高度角从高到低排列；采样时在相邻两帧之间平滑插值。
#[derive(Clone, Copy)]
pub(crate) struct Stop {
    pub altitude: f32,
    pub daylight: f32,
    pub sun: [f32; 3],
    pub sun_intensity: f32,
    pub ambient: [f32; 3],
    pub ambient_scale: f32,
    pub horizon: [f32; 3],
    pub zenith: [f32; 3],
    pub night: f32,
    pub twilight: f32,
}

#[rustfmt::skip]
const STOPS: [Stop; 10] = [
    Stop { altitude: 90.0, daylight: 1.00, sun: [1.00, 0.88, 0.71], sun_intensity: 1.18,
           ambient: [0.34, 0.45, 0.63], ambient_scale: 1.00,
           horizon: [0.34, 0.62, 0.88], zenith: [0.035, 0.20, 0.62], night: 0.00, twilight: 0.00 },
    Stop { altitude: 20.0, daylight: 1.00, sun: [1.00, 0.80, 0.56], sun_intensity: 1.12,
           ambient: [0.35, 0.46, 0.64], ambient_scale: 1.00,
           horizon: [0.36, 0.62, 0.86], zenith: [0.035, 0.20, 0.62], night: 0.00, twilight: 0.00 },
    Stop { altitude: 6.0, daylight: 0.90, sun: [1.00, 0.66, 0.36], sun_intensity: 0.95,
           ambient: [0.34, 0.39, 0.57], ambient_scale: 0.85,
           horizon: [0.52, 0.60, 0.78], zenith: [0.06, 0.18, 0.50], night: 0.00, twilight: 0.35 },
    Stop { altitude: 0.0, daylight: 0.52, sun: [1.00, 0.48, 0.16], sun_intensity: 0.92,
           ambient: [0.09, 0.16, 0.34], ambient_scale: 0.42,
           horizon: [0.72, 0.21, 0.045], zenith: [0.012, 0.095, 0.215], night: 0.00, twilight: 1.00 },
    Stop { altitude: -1.0, daylight: 0.36, sun: [0.95, 0.34, 0.12], sun_intensity: 0.00,
           ambient: [0.048, 0.09, 0.24], ambient_scale: 0.22,
           horizon: [0.46, 0.105, 0.028], zenith: [0.010, 0.062, 0.185], night: 0.00, twilight: 0.82 },
    Stop { altitude: -6.0, daylight: 0.12, sun: [0.85, 0.28, 0.12], sun_intensity: 0.00,
           ambient: [0.014, 0.032, 0.085], ambient_scale: 0.10,
           horizon: [0.22, 0.050, 0.028], zenith: [0.005, 0.025, 0.085], night: 0.08, twilight: 0.34 },
    Stop { altitude: -12.0, daylight: 0.035, sun: [0.30, 0.20, 0.30], sun_intensity: 0.00,
           ambient: [0.007, 0.016, 0.047], ambient_scale: 0.045,
           horizon: [0.022, 0.040, 0.11], zenith: [0.002, 0.009, 0.034], night: 0.58, twilight: 0.08 },
    Stop { altitude: -18.0, daylight: 0.008, sun: [0.10, 0.10, 0.16], sun_intensity: 0.00,
           ambient: [0.004, 0.009, 0.026], ambient_scale: 0.02,
           horizon: [0.005, 0.011, 0.035], zenith: [0.0008, 0.003, 0.014], night: 0.98, twilight: 0.00 },
    Stop { altitude: -40.0, daylight: 0.00, sun: [0.05, 0.06, 0.10], sun_intensity: 0.00,
           ambient: [0.003, 0.007, 0.022], ambient_scale: 0.02,
           horizon: [0.004, 0.009, 0.030], zenith: [0.0006, 0.0025, 0.012], night: 1.00, twilight: 0.00 },
    Stop { altitude: -90.0, daylight: 0.00, sun: [0.05, 0.06, 0.10], sun_intensity: 0.00,
           ambient: [0.003, 0.007, 0.022], ambient_scale: 0.02,
           horizon: [0.004, 0.009, 0.030], zenith: [0.0006, 0.0025, 0.012], night: 1.00, twilight: 0.00 },
];

pub(crate) fn sample(altitude_deg: f32) -> Stop {
    if altitude_deg >= STOPS[0].altitude {
        return STOPS[0];
    }
    for pair in STOPS.windows(2) {
        let (high, low) = (pair[0], pair[1]);
        if altitude_deg >= low.altitude {
            let t = (altitude_deg - low.altitude) / (high.altitude - low.altitude);
            return low.mix(high, smoothstep(t));
        }
    }
    STOPS[STOPS.len() - 1]
}

fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn mix3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

impl Stop {
    fn mix(self, other: Self, t: f32) -> Self {
        let fade = |a: f32, b: f32| a + (b - a) * t;
        Self {
            altitude: fade(self.altitude, other.altitude),
            daylight: fade(self.daylight, other.daylight),
            sun: mix3(self.sun, other.sun, t),
            sun_intensity: fade(self.sun_intensity, other.sun_intensity),
            ambient: mix3(self.ambient, other.ambient, t),
            ambient_scale: fade(self.ambient_scale, other.ambient_scale),
            horizon: mix3(self.horizon, other.horizon, t),
            zenith: mix3(self.zenith, other.zenith, t),
            night: fade(self.night, other.night),
            twilight: fade(self.twilight, other.twilight),
        }
    }
}
