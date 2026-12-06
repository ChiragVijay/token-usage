//! Div-based charts. Every chart draws both axes: a y axis with rounded tick
//! values and gridlines (or an x value axis for horizontal bars) and a labelled
//! category axis.

/// Rounded axis ceiling: returns `(step, ticks)` with `step * ticks >= max`.
pub fn nice_scale(max: f64) -> (f64, usize) {
    if !(max.is_finite() && max > 0.) {
        return (1., 1);
    }
    let raw = max / 4.;
    let magnitude = 10f64.powf(raw.log10().floor());
    let normalized = raw / magnitude;
    let nice = [1., 2., 2.5, 5., 10.]
        .into_iter()
        .find(|step| normalized <= *step + 1e-9)
        .unwrap_or(10.);
    let step = nice * magnitude;
    let ticks = ((max / step) - 1e-9).ceil().clamp(1., 4.) as usize;
    (step, ticks)
}
/// Compact axis numbers: 0, 250, 1.5K, 2M.
pub fn short_number(value: f64) -> String {
    let (scaled, suffix) = if value >= 1e9 {
        (value / 1e9, "B")
    } else if value >= 1e6 {
        (value / 1e6, "M")
    } else if value >= 1e3 {
        (value / 1e3, "K")
    } else {
        (value, "")
    };
    let text = if scaled >= 100. || scaled.fract().abs() < 1e-6 {
        format!("{scaled:.0}")
    } else {
        format!("{scaled:.1}").trim_end_matches(".0").to_string()
    };
    format!("{text}{suffix}")
}
pub fn short_money(value: f64, step: f64) -> String {
    if step < 0.1 {
        format!("${value:.2}")
    } else if step < 1. {
        format!("${value:.1}")
    } else {
        format!("${}", short_number(value))
    }
}

#[cfg(test)]
mod tests {
    use super::{nice_scale, short_money, short_number};
    #[test]
    fn scale_rounds_up_to_a_readable_ceiling() {
        assert_eq!(nice_scale(0.), (1., 1));
        let (step, ticks) = nice_scale(4_270_000.);
        assert!(step * ticks as f64 >= 4_270_000.);
        assert_eq!(step, 2_000_000.);
        assert_eq!(ticks, 3);
        let (step, ticks) = nice_scale(0.31);
        assert!((step - 0.1).abs() < 1e-9 && ticks == 4);
        for max in [1., 7., 99., 1234., 0.003] {
            let (step, ticks) = nice_scale(max);
            assert!(step * ticks as f64 >= max && ticks <= 4, "{max}");
        }
    }
    #[test]
    fn axis_text_is_short() {
        assert_eq!(short_number(0.), "0");
        assert_eq!(short_number(2_500.), "2.5K");
        assert_eq!(short_number(2_000_000.), "2M");
        assert_eq!(short_money(0.25, 0.05), "$0.25");
        assert_eq!(short_money(20., 5.), "$20");
    }
}
