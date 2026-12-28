/// Betaflight "Betaflight" rate type, so values can be copied straight from
/// the configurator.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rates {
    /// Center sensitivity. 1.0 gives 200 deg/s at full stick before super rate.
    pub rc_rate: f32,
    /// Boosts the ends of the stick. 0.7 with rc_rate 1.0 gives 667 deg/s.
    pub super_rate: f32,
    /// Softens the center. 0 is linear, 1 is fully cubic.
    pub expo: f32,
}

impl Rates {
    pub const fn new(rc_rate: f32, super_rate: f32, expo: f32) -> Self {
        Self { rc_rate, super_rate, expo }
    }

    /// Rate at full stick, deg/s.
    #[cfg(test)]
    pub fn max_deg_s(&self) -> f32 {
        apply_rate_curve(1.0, self)
    }
}

/// Betaflight's default rate limit, deg/s. Its rate curve never goes past it.
const RATE_LIMIT: f32 = 1998.0;

/// Convert a stick deflection in [-1, 1] to a rate setpoint in deg/s using the
/// same formula as Betaflight's `applyBetaflightRates`.
pub fn apply_rate_curve(stick: f32, rates: &Rates) -> f32 {
    let stick = stick.clamp(-1.0, 1.0);
    let abs = stick.abs();

    // Expo: blend between linear and stick * |stick|^3.
    let cmd = stick * abs * abs * abs * rates.expo + stick * (1.0 - rates.expo);

    // Betaflight stretches rc_rate above 2.0 so the slider keeps a useful range.
    let rc_rate = if rates.rc_rate > 2.0 {
        rates.rc_rate + 14.54 * (rates.rc_rate - 2.0)
    } else {
        rates.rc_rate
    };

    let mut rate = 200.0 * rc_rate * cmd;
    if rates.super_rate > 0.0 {
        let factor = 1.0 / (1.0 - cmd.abs() * rates.super_rate).clamp(0.01, 1.0);
        rate *= factor;
    }
    rate.clamp(-RATE_LIMIT, RATE_LIMIT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn betaflight_defaults_give_667_deg_s() {
        let r = Rates::new(1.0, 0.7, 0.0);
        assert!((r.max_deg_s() - 666.7).abs() < 0.5);
        assert_eq!(apply_rate_curve(0.0, &r), 0.0);
        assert!((apply_rate_curve(-1.0, &r) + 666.7).abs() < 0.5);
    }

    #[test]
    fn rates_stop_at_the_limit() {
        let wild = Rates::new(2.55, 0.75, 0.0);
        assert_eq!(wild.max_deg_s(), 1998.0);
        assert_eq!(apply_rate_curve(-1.0, &wild), -1998.0);
    }

    #[test]
    fn expo_softens_center_but_not_ends() {
        let linear = Rates::new(1.0, 0.7, 0.0);
        let soft = Rates::new(1.0, 0.7, 0.5);
        assert!(apply_rate_curve(0.3, &soft) < apply_rate_curve(0.3, &linear));
        assert!((soft.max_deg_s() - linear.max_deg_s()).abs() < 0.01);
    }
}
