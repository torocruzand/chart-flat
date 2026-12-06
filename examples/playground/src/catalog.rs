//! The examples the playground shows: every chart type and feature, each
//! with switchable variants, a code snippet, a description and the
//! features it demonstrates.
//!
//! A variant builds its chart without size, theme or font: the app adds
//! those (scaled for HiDPI), plus the hidden series and the pointer.

use std::sync::Arc;

use crate::icons::Icon;
use chart_flat::{
    Align, Axis, AxisId, AxisPosition, BarLabelMode, Chart, Easing, Highlights, LegendMode, LegendPosition,
    NumberFormat, ScaleKind, Series, SliceLabels, TimeUnit, TooltipMode,
};

/// Sidebar section of an example.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    /// Chart types.
    Charts,
    /// Features.
    Features,
}

/// How a variant's entry animation starts (the replay button reruns it).
#[derive(Clone, Copy)]
pub enum Entry {
    /// Values rise from the baseline, markers grow, pies sweep.
    Rise(Easing),
    /// Rise while drawing from left to right.
    Reveal(Easing),
    /// Morph from another dataset into this one.
    Morph(fn() -> Chart, Easing),
}

/// One switchable variant of an example.
pub struct Variant {
    /// Pill label.
    pub name: &'static str,
    /// Builds the chart (no size, theme or font).
    pub build: fn() -> Chart,
    /// The entry animation.
    pub entry: Entry,
    /// The Rust code shown in the code panel.
    pub code: &'static str,
}

/// One example: a sidebar entry with its variants.
pub struct Example {
    /// Sidebar section.
    pub section: Section,
    /// Sidebar label (also the breadcrumb's middle step).
    pub nav: &'static str,
    /// Sidebar icon.
    pub icon: Icon,
    /// Card title.
    pub title: &'static str,
    /// One-line subtitle.
    pub subtitle: &'static str,
    /// "About this example" text.
    pub about: &'static str,
    /// "Features demonstrated" checklist.
    pub features: &'static [&'static str],
    /// The variants, the first selected by default.
    pub variants: Vec<Variant>,
}

impl Example {
    /// `true` when `query` (lower case) appears in the example's labels,
    /// variant names, description or features.
    pub fn matches(&self, query: &str) -> bool {
        if query.is_empty() {
            return true;
        }
        let hit = |s: &str| s.to_lowercase().contains(query);
        hit(self.nav)
            || hit(self.title)
            || hit(self.subtitle)
            || hit(self.about)
            || self.features.iter().any(|f| hit(f))
            || self.variants.iter().any(|v| hit(v.name))
    }
}

const MONTHS: [&str; 6] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun"];
const QUARTERS: [&str; 4] = ["Q1", "Q2", "Q3", "Q4"];
const RISE: Entry = Entry::Rise(Easing::QuartOut);

/// A deterministic pseudo-random sequence in `0..1` (xorshift).
fn noise(seed: u64, n: usize) -> Vec<f64> {
    let mut x = seed.max(1);
    (0..n)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x % 10_000) as f64 / 10_000.0
        })
        .collect()
}

fn dataset_a() -> Vec<f64> {
    vec![35.0, 51.0, 43.0, 58.0, 61.0, 74.0]
}
fn dataset_b() -> Vec<f64> {
    vec![22.0, 35.0, 28.0, 40.0, 49.0, 59.0]
}
fn dataset_c() -> Vec<f64> {
    vec![13.0, 20.0, 17.0, 27.0, 32.0, 40.0]
}

fn multi_lines() -> Chart {
    Chart::new(1, 1)
        .title("Revenue by region")
        .categories(MONTHS)
        .x_axis(Axis::new().kind(ScaleKind::Categorical))
        .series(Series::line("Dataset A", dataset_a()))
        .series(Series::line("Dataset B", dataset_b()))
        .series(Series::line("Dataset C", dataset_c()))
}

fn traffic_bubbles(fixed: bool) -> Chart {
    let latency = vec![27.0, 29.0, 32.0, 54.0, 60.0, 63.0, 66.0, 84.0, 88.0];
    let cost = vec![54.0, 29.0, 13.0, 54.0, 83.0, 22.0, 15.0, 52.0, 48.0];
    let traffic = vec![30.0, 90.0, 12.0, 45.0, 100.0, 6.0, 1.5, 1.0, 2.0];
    let jobs_latency = vec![48.0, 50.0, 51.0, 53.0, 70.0, 71.0, 76.0, 85.0, 87.0];
    let jobs_cost = vec![68.0, 31.0, 41.0, 42.0, 84.0, 56.0, 79.0, 18.0, 65.0];
    let jobs_traffic = vec![50.0, 50.0, 30.0, 8.0, 50.0, 4.0, 50.0, 4.0, 1.0];
    let (x, y) = if fixed {
        (Axis::new().min(0.0).max(100.0), Axis::new().min(0.0).max(100.0))
    } else {
        (Axis::new(), Axis::new())
    };
    Chart::new(1, 1)
        .title("Cost vs. latency, sized by traffic")
        .x_axis(x.title("p95 latency (ms)"))
        .y_axis(y.title("cost"))
        .series(Series::bubble("Services", cost, traffic).with_x(latency))
        .series(Series::bubble("Jobs", jobs_cost, jobs_traffic).with_x(jobs_latency))
}

fn deploys() -> Chart {
    Chart::new(1, 1)
        .title("Deploys per quarter")
        .categories(QUARTERS)
        .series(Series::bar("North", vec![12.0, 18.0, 15.0, 22.0]))
        .series(Series::bar("South", vec![9.0, 14.0, 17.0, 19.0]))
        .series(Series::bar("West", vec![6.0, 8.0, 11.0, 13.0]))
}

fn storage() -> Chart {
    Chart::new(1, 1)
        .title("Storage by type")
        .categories(["Video", "Images", "Docs", "Code", "Logs"])
}

fn radar_models() -> Chart {
    Chart::new(1, 1)
        .title("Car comparison")
        .categories(["Speed", "Power", "Range", "Comfort", "Safety", "Price"])
        .series(Series::radar("Model A", vec![65.0, 59.0, 90.0, 81.0, 56.0, 55.0]))
        .series(Series::radar("Model B", vec![28.0, 48.0, 40.0, 19.0, 96.0, 27.0]))
}

fn stars() -> Chart {
    Chart::new(1, 1)
        .title("GitHub stars (k)")
        .horizontal(true)
        .categories(["Rust", "Go", "TypeScript", "Python", "Zig"])
        .series(Series::bar("2024", [98.0, 120.0, 100.0, 60.0, 34.0]))
        .series(Series::bar("2025", [110.0, 125.0, 104.0, 66.0, 41.0]))
}

fn net_revenue() -> Chart {
    Chart::new(1, 1)
        .title("Net revenue by quarter")
        .stacked(true)
        .categories(QUARTERS)
        .series(Series::horizontal_bar("New", [8.0, 10.0, 12.0, 9.0]))
        .series(Series::horizontal_bar("Expansion", [4.0, 5.0, 3.0, 6.0]))
        .series(Series::horizontal_bar("Churn", [-3.0, -2.0, -4.0, -2.0]))
}

fn latency_band() -> Chart {
    Chart::new(1, 1)
        .title("Request latency, p50 with p10-p90")
        .y_axis(Axis::new().format(NumberFormat::Custom(Arc::new(|v| format!("{v:.0} ms")))))
        .series(
            Series::line("p50", [120.0, 132.0, 125.0, 150.0, 142.0, 170.0, 160.0, 175.0]).confidence_band(
                [95.0, 105.0, 98.0, 118.0, 110.0, 130.0, 124.0, 138.0],
                [150.0, 168.0, 160.0, 198.0, 182.0, 226.0, 210.0, 232.0],
            ),
        )
}

fn build_times() -> Chart {
    Chart::new(1, 1)
        .title("Build time by runner (mean, 1 sd)")
        .categories(["linux", "macos", "windows"])
        .series(Series::bar("debug", [4.2, 6.1, 7.4]).error_margins([0.4, 0.9, 1.3]))
        .series(Series::bar("release", [7.9, 10.2, 12.8]).error_margins([0.6, 1.1, 2.0]))
}

fn wind_rose() -> Chart {
    Chart::new(1, 1)
        .title("Wind by direction")
        .categories(["N", "NE", "E", "SE", "S", "SW", "W", "NW"])
        .series(Series::polar_area(
            "hours",
            vec![11.0, 16.0, 7.0, 3.0, 14.0, 9.0, 12.0, 5.0],
        ))
}

fn revenue_margin() -> Chart {
    Chart::new(1, 1)
        .title("Revenue and margin")
        .categories(QUARTERS)
        .y_axis(Axis::new().format(NumberFormat::Currency('$')).title("revenue"))
        .y2_axis(
            Axis::new()
                .format(NumberFormat::Percent)
                .title("margin")
                .suggested_max(0.3),
        )
        .series(Series::bar("revenue", vec![120_000.0, 180_000.0, 150_000.0, 210_000.0]))
        .series(Series::line("margin", vec![0.12, 0.18, 0.15, 0.22]).y_axis(AxisId::Secondary))
}

fn trading_days() -> Chart {
    let day = 86_400.0;
    let start = 1_704_153_600.0;
    let days: Vec<f64> = (0..60)
        .map(|i| start + f64::from(i) * day)
        .filter(|t| {
            let weekday = ((t / day).floor() as i64 + 4).rem_euclid(7);
            weekday != 0 && weekday != 6
        })
        .collect();
    let prices: Vec<f64> = (0..days.len())
        .map(|i| 100.0 + (i as f64 * 0.5).sin() * 6.0 + i as f64 * 0.3)
        .collect();
    Chart::new(1, 1)
        .title("Closing price (trading days)")
        .x_axis(Axis::timeseries())
        .series(Series::line("close", prices).with_x(days))
}

fn requests() -> Chart {
    Chart::new(1, 1)
        .title("Requests per hour")
        .x_axis(Axis::new().title("hour"))
        .series(Series::area("api", vec![3.0, 5.0, 4.0, 8.0, 6.0, 9.0, 7.0, 10.0]))
}

fn wave(n: usize, seed: u64) -> Vec<f64> {
    noise(seed, n)
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let t = i as f64 / n as f64;
            50.0 + 30.0 * (t * 37.0).sin() + 12.0 * (t * 211.0).cos() + 8.0 * r
        })
        .collect()
}

/// Every example, in sidebar order.
#[expect(clippy::too_many_lines, reason = "the catalog is data")]
pub fn catalog() -> Vec<Example> {
    vec![
        Example {
            section: Section::Charts,
            nav: "Line Charts",
            icon: Icon::Line,
            title: "Multi-Series Line",
            subtitle: "Compare multiple datasets over time.",
            about: "Three datasets drawn as lines with direct end-value labels. Hover a month to see every series at that x in one tooltip (index mode), and click a legend entry to hide or show a series: the axis and the other lines slide smoothly.",
            features: &[
                "Multiple datasets",
                "Index tooltip and crosshair",
                "Clickable legend",
                "Gaps split or bridged",
            ],
            variants: vec![
                Variant {
                    name: "Default",
                    build: multi_lines,
                    entry: RISE,
                    code: "let chart = Chart::new(720, 360)\n    .title(\"Revenue by region\")\n    .categories([\"Jan\", \"Feb\", \"Mar\", \"Apr\", \"May\", \"Jun\"])\n    .series(Series::line(\"Dataset A\", a))\n    .series(Series::line(\"Dataset B\", b))\n    .series(Series::line(\"Dataset C\", c));\nchart.render_into(&mut scene)?;",
                },
                Variant {
                    name: "Area Fill",
                    build: || {
                        Chart::new(1, 1)
                            .title("Revenue by region")
                            .series(Series::area("Dataset A", dataset_a()))
                            .series(Series::area("Dataset B", dataset_b()))
                    },
                    entry: Entry::Reveal(Easing::CubicOut),
                    code: "let chart = Chart::new(720, 360)\n    .series(Series::area(\"Dataset A\", a))\n    .series(Series::area(\"Dataset B\", b));\n// Entry: rise while drawing left to right.\nlet from = chart.entry_state()?.with_reveal(0.0);",
                },
                Variant {
                    name: "With Gaps",
                    build: || {
                        Chart::new(1, 1)
                            .title("Latency with outages")
                            .series(Series::line(
                                "p50",
                                vec![12.0, 14.0, f64::NAN, 13.0, 18.0, f64::NAN, f64::NAN, 17.0, 19.0],
                            ))
                            .series(Series::line(
                                "p99",
                                vec![30.0, 34.0, 31.0, f64::NAN, 38.0, 41.0, 39.0, 44.0, 40.0],
                            ))
                    },
                    entry: RISE,
                    code: "// NaN splits a line into separate runs.\nSeries::line(\"p50\", vec![12.0, 14.0, f64::NAN, 13.0, 18.0])",
                },
                Variant {
                    name: "Span Gaps",
                    build: || {
                        Chart::new(1, 1).title("Latency, gaps bridged").series(
                            Series::line(
                                "p50",
                                vec![12.0, 14.0, f64::NAN, 13.0, 18.0, f64::NAN, f64::NAN, 17.0, 19.0],
                            )
                            .span_gaps(true),
                        )
                    },
                    entry: RISE,
                    code: "Series::line(\"p50\", values).span_gaps(true)",
                },
                Variant {
                    name: "Nearest Tooltip",
                    build: || multi_lines().tooltip_mode(TooltipMode::Nearest),
                    entry: RISE,
                    code: "multi_lines().tooltip_mode(TooltipMode::Nearest)",
                },
            ],
        },
        Example {
            section: Section::Charts,
            nav: "Bar Charts",
            icon: Icon::Bar,
            title: "Grouped and Stacked Bars",
            subtitle: "Categories side by side or stacked, positive and negative.",
            about: "Bars at most 24 px wide with rounded data ends. The tallest grouped bar is labeled at its tip. Hover a quarter to lighten its bars and list every series; click the legend to hide a series and watch the others close the gap.",
            features: &[
                "Grouped and stacked bars",
                "Negative stacks",
                "Hover lightening",
                "Peak value label",
            ],
            variants: vec![
                Variant {
                    name: "Grouped",
                    build: deploys,
                    entry: RISE,
                    code: "Chart::new(720, 360)\n    .categories([\"Q1\", \"Q2\", \"Q3\", \"Q4\"])\n    .series(Series::bar(\"North\", north))\n    .series(Series::bar(\"South\", south))\n    .series(Series::bar(\"West\", west))",
                },
                Variant {
                    name: "Stacked",
                    build: || deploys().stacked(true).title("Deploys per quarter (stacked)"),
                    entry: RISE,
                    code: "deploys().stacked(true)",
                },
                Variant {
                    name: "Negative Values",
                    build: || {
                        Chart::new(1, 1)
                            .title("Net revenue")
                            .stacked(true)
                            .categories(QUARTERS)
                            .series(Series::bar("New", vec![8.0, 10.0, 12.0, 9.0]))
                            .series(Series::bar("Expansion", vec![4.0, 5.0, 3.0, 6.0]))
                            .series(Series::bar("Churn", vec![-3.0, -2.0, -4.0, -2.0]))
                    },
                    entry: Entry::Rise(Easing::SPRING),
                    code: "Chart::new(720, 360)\n    .stacked(true)\n    .series(Series::bar(\"New\", new))\n    .series(Series::bar(\"Churn\", vec![-3.0, -2.0, -4.0, -2.0]))",
                },
                Variant {
                    name: "Many Categories",
                    build: || {
                        let hours: Vec<String> = (0..48).map(|h| format!("{:02}:{:02}", h / 2, (h % 2) * 30)).collect();
                        let load: Vec<f64> = wave(48, 7);
                        Chart::new(1, 1)
                            .title("Load by half hour")
                            .categories(hours)
                            .series(Series::bar("load", load))
                    },
                    entry: RISE,
                    code: "// Dense labels thin to a regular stride.\nChart::new(720, 360).categories(hours).series(Series::bar(\"load\", load))",
                },
            ],
        },
        Example {
            section: Section::Charts,
            nav: "Horizontal Bars",
            icon: Icon::HBar,
            title: "Horizontal Bars",
            subtitle: "One row per category, values along x.",
            about: "Chart::horizontal(true), or Series::horizontal_bar, lays bars out in rows: names on the left, the value axis below, bars from zero to the right and negatives to the left. Grouping, stacking, labels, hover, tooltips, legend toggles and the entry animation all work as on vertical bars.",
            features: &[
                "Grouped and stacked rows",
                "Negative stacks to the left",
                "End and inside labels",
                "Horizontal error bars",
            ],
            variants: vec![
                Variant {
                    name: "Grouped",
                    build: stars,
                    entry: Entry::Rise(Easing::CubicOut),
                    code: "Chart::horizontal_bar_chart(480, 280, langs, [\n    (\"2024\", [98.0, 120.0, 100.0, 60.0, 34.0]),\n    (\"2025\", [110.0, 125.0, 104.0, 66.0, 41.0]),\n])",
                },
                Variant {
                    name: "Stacked",
                    build: || net_revenue().bar_label_mode(BarLabelMode::All),
                    entry: Entry::Rise(Easing::CubicOut),
                    code: "Chart::new(480, 280)\n    .stacked(true)\n    .bar_label_mode(BarLabelMode::All)\n    .series(Series::horizontal_bar(\"New\", new))\n    .series(Series::horizontal_bar(\"Churn\", churn))",
                },
                Variant {
                    name: "All Labels",
                    build: || stars().bar_label_mode(BarLabelMode::All),
                    entry: Entry::Rise(Easing::QuartOut),
                    code: "stars().bar_label_mode(BarLabelMode::All)",
                },
                Variant {
                    name: "Error Bars",
                    build: || {
                        Chart::new(1, 1)
                            .title("Throughput (req/s, min-max)")
                            .horizontal(true)
                            .categories(["axum", "actix", "rocket", "warp"])
                            .series(
                                Series::bar("median", [1250.0, 1320.0, 860.0, 1180.0])
                                    .error_bars([1100.0, 1190.0, 700.0, 1000.0], [1380.0, 1460.0, 980.0, 1300.0]),
                            )
                            .y_axis(Axis::new().format(NumberFormat::Compact))
                    },
                    entry: Entry::Rise(Easing::CubicOut),
                    code: "Series::bar(\"median\", medians)\n    .error_bars(mins, maxs)",
                },
            ],
        },
        Example {
            section: Section::Charts,
            nav: "Pie & Doughnut",
            icon: Icon::Pie,
            title: "Pie and Donut",
            subtitle: "Shares of a whole, full circles or partial arcs.",
            about: "Slices share the arc in proportion to their values, named outside on leader lines. Hover a slice to grow it outward with its tooltip outside the ring; click legend entries to hide slices.",
            features: &[
                "Pie and donut",
                "Half donut gauge",
                "Slice label modes",
                "Partial arcs",
                "Slice pop-out on hover",
            ],
            variants: vec![
                Variant {
                    name: "Pie",
                    build: || storage().series(Series::pie("storage", vec![46.0, 27.0, 14.0, 9.0, 4.0])),
                    entry: Entry::Rise(Easing::CubicOut),
                    code: "Chart::new(480, 360)\n    .categories([\"Video\", \"Images\", \"Docs\", \"Code\", \"Logs\"])\n    .series(Series::pie(\"storage\", values))",
                },
                Variant {
                    name: "Donut",
                    build: || {
                        storage()
                            .legend(LegendMode::Show)
                            .series(Series::donut("storage", vec![46.0, 27.0, 14.0, 9.0, 4.0]).center_text("2.4", "TB"))
                    },
                    entry: Entry::Rise(Easing::CubicOut),
                    code: "Series::donut(\"storage\", values).center_text(\"2.4\", \"TB\")",
                },
                Variant {
                    name: "Half Donut Gauge",
                    build: || {
                        Chart::new(1, 1).title("Disk used").categories(["Used", "Free"]).series(
                            Series::donut("disk", vec![72.0, 28.0])
                                .rotation_deg(-180.0)
                                .circumference_deg(180.0)
                                .unlabeled_slices(&[1])
                                .slice_labels(SliceLabels::None)
                                .center_text("72%", "of 2 TB"),
                        )
                    },
                    entry: Entry::Rise(Easing::CubicOut),
                    code: "Series::donut(\"disk\", vec![72.0, 28.0])\n    .rotation_deg(-180.0)\n    .circumference_deg(180.0)\n    .unlabeled_slices(&[1]) // the free part: no label, hover or legend\n    .slice_labels(SliceLabels::None) // the ring fills the plot\n    .center_text(\"72%\", \"of 2 TB\")",
                },
                Variant {
                    name: "Labels Inside",
                    build: || {
                        storage().series(
                            Series::donut("storage", vec![46.0, 27.0, 14.0, 9.0, 4.0])
                                .slice_labels(SliceLabels::Inside),
                        )
                    },
                    entry: Entry::Rise(Easing::CubicOut),
                    code: "Series::donut(\"storage\", values).slice_labels(SliceLabels::Inside)",
                },
                Variant {
                    name: "270° Arc",
                    build: || {
                        storage()
                            .series(Series::donut("storage", vec![46.0, 27.0, 14.0, 9.0, 4.0]).circumference_deg(270.0))
                    },
                    entry: Entry::Rise(Easing::CubicOut),
                    code: "Series::donut(\"storage\", values).circumference_deg(270.0)",
                },
            ],
        },
        Example {
            section: Section::Charts,
            nav: "Radar Charts",
            icon: Icon::Radar,
            title: "Radar",
            subtitle: "Several quantities per item, one spoke each.",
            about: "Each series is a closed, translucently filled polygon over a radial linear scale, one spoke per category. The scale takes the y axis's options; legend clicks fade a series and rescale the rings.",
            features: &[
                "Radial linear scale",
                "Polygon rings and spokes",
                "Vertex hover and tooltips",
                "Animated toggles",
            ],
            variants: vec![
                Variant {
                    name: "Two Models",
                    build: radar_models,
                    entry: Entry::Rise(Easing::CubicOut),
                    code: "Chart::new(480, 400)\n    .categories([\"Speed\", \"Power\", \"Range\", \"Comfort\", \"Safety\", \"Price\"])\n    .series(Series::radar(\"Model A\", a))\n    .series(Series::radar(\"Model B\", b))",
                },
                Variant {
                    name: "Fixed Scale",
                    build: || radar_models().y_axis(Axis::new().min(0.0).max(100.0).ticks(5)),
                    entry: Entry::Rise(Easing::SPRING),
                    code: "radar.y_axis(Axis::new().min(0.0).max(100.0))",
                },
                Variant {
                    name: "Rotated",
                    build: || {
                        Chart::new(1, 1)
                            .title("Skills")
                            .categories(["Rust", "Design", "Ops", "Data", "Writing"])
                            .series(Series::radar("me", vec![9.0, 6.0, 7.0, 5.0, 8.0]).rotation_deg(-54.0))
                    },
                    entry: Entry::Rise(Easing::CubicOut),
                    code: "Series::radar(\"me\", values).rotation_deg(-54.0)",
                },
            ],
        },
        Example {
            section: Section::Charts,
            nav: "Polar Area",
            icon: Icon::Polar,
            title: "Polar Area",
            subtitle: "Equal angles, radius by value.",
            about: "Every slice gets the same angle and a radius proportional to its value on a radial scale from zero. Hover grows a slice outward; legend clicks hide slices.",
            features: &[
                "Radial scale from zero",
                "Circular rings",
                "Slice growth on hover",
                "Slice toggles",
            ],
            variants: vec![
                Variant {
                    name: "Wind",
                    build: wind_rose,
                    entry: Entry::Rise(Easing::CubicOut),
                    code: "Chart::new(480, 400)\n    .categories([\"N\", \"NE\", \"E\", \"SE\", \"S\", \"SW\", \"W\", \"NW\"])\n    .series(Series::polar_area(\"hours\", values))",
                },
                Variant {
                    name: "Legend Right",
                    build: || wind_rose().legend_position(LegendPosition::Right),
                    entry: Entry::Rise(Easing::QuartOut),
                    code: "wind_rose().legend_position(LegendPosition::Right)",
                },
            ],
        },
        Example {
            section: Section::Charts,
            nav: "Scatter Charts",
            icon: Icon::Scatter,
            title: "Scatter",
            subtitle: "Two quantities per point.",
            about: "Points with a surface ring so overlaps stay apart. Hover a point for the nearest-mark tooltip: it grows inside a soft halo.",
            features: &["Explicit x values", "Nearest tooltip", "Halo hover", "Log axis"],
            variants: vec![
                Variant {
                    name: "Default",
                    build: || {
                        let r = noise(3, 80);
                        let xs: Vec<f64> = r.iter().map(|v| 150.0 + v * 45.0).collect();
                        let ys: Vec<f64> = xs
                            .iter()
                            .zip(noise(5, 80))
                            .map(|(x, n)| (x - 100.0) * 0.9 + n * 20.0)
                            .collect();
                        Chart::new(1, 1)
                            .title("Height vs. weight")
                            .x_axis(Axis::new().title("height (cm)"))
                            .y_axis(Axis::new().title("weight (kg)"))
                            .series(Series::scatter("people", ys).with_x(xs))
                    },
                    entry: Entry::Rise(Easing::CubicOut),
                    code: "Series::scatter(\"people\", weights).with_x(heights)",
                },
                Variant {
                    name: "Two Series",
                    build: || {
                        let a: Vec<f64> = noise(11, 40).iter().map(|v| v * 10.0).collect();
                        let b: Vec<f64> = noise(13, 40).iter().map(|v| 3.0 + v * 8.0).collect();
                        let xa: Vec<f64> = noise(17, 40).iter().map(|v| v * 10.0).collect();
                        let xb: Vec<f64> = noise(19, 40).iter().map(|v| v * 10.0).collect();
                        Chart::new(1, 1)
                            .title("Two clusters")
                            .series(Series::scatter("control", a).with_x(xa))
                            .series(Series::scatter("treatment", b).with_x(xb))
                    },
                    entry: Entry::Rise(Easing::CubicOut),
                    code: ".series(Series::scatter(\"control\", a).with_x(xa))\n.series(Series::scatter(\"treatment\", b).with_x(xb))",
                },
                Variant {
                    name: "Log X",
                    build: || {
                        let xs: Vec<f64> = (0..30).map(|i| 10f64.powf(f64::from(i) / 6.0)).collect();
                        let ys: Vec<f64> = xs.iter().map(|x| x.log10() * 10.0 + 3.0).collect();
                        Chart::new(1, 1)
                            .title("Throughput by payload size")
                            .x_axis(Axis::new().kind(ScaleKind::Log).title("bytes"))
                            .series(Series::scatter("runs", ys).with_x(xs))
                    },
                    entry: Entry::Rise(Easing::CubicOut),
                    code: ".x_axis(Axis::new().kind(ScaleKind::Log))",
                },
            ],
        },
        Example {
            section: Section::Charts,
            nav: "Bubble Charts",
            icon: Icon::Bubble,
            title: "Bubble",
            subtitle: "A size channel on top of x and y.",
            about: "Bubble area is proportional to size. Fills are translucent with a border in the series color, so overlapping bubbles stay readable; auto axes leave room so nothing is clipped, fixed axes are kept exactly.",
            features: &[
                "Area-proportional radii",
                "Translucent overlap",
                "Never clipped",
                "Fixed or auto axes",
            ],
            variants: vec![
                Variant {
                    name: "Auto Axes",
                    build: || traffic_bubbles(false),
                    entry: Entry::Rise(Easing::CubicOut),
                    code: "Series::bubble(\"Services\", cost, traffic).with_x(latency)",
                },
                Variant {
                    name: "Fixed Axes",
                    build: || traffic_bubbles(true),
                    entry: Entry::Rise(Easing::CubicOut),
                    code: ".x_axis(Axis::new().min(0.0).max(100.0))\n.y_axis(Axis::new().min(0.0).max(100.0))",
                },
            ],
        },
        Example {
            section: Section::Charts,
            nav: "Area Charts",
            icon: Icon::Area,
            title: "Area",
            subtitle: "A line over a soft gradient to the baseline.",
            about: "Areas draw a gradient from 28% of the series color at the top to 2% at the baseline, under every line and bar.",
            features: &["Gradient fill", "Overlapping areas", "Left-to-right reveal"],
            variants: vec![
                Variant {
                    name: "Single",
                    build: requests,
                    entry: Entry::Reveal(Easing::CubicOut),
                    code: "Series::area(\"api\", values)",
                },
                Variant {
                    name: "Overlapping",
                    build: || requests().series(Series::area("web", vec![2.0, 3.0, 2.5, 4.0, 5.5, 5.0, 6.5, 6.0])),
                    entry: Entry::Reveal(Easing::CubicOut),
                    code: ".series(Series::area(\"api\", api))\n.series(Series::area(\"web\", web))",
                },
            ],
        },
        Example {
            section: Section::Charts,
            nav: "Sparklines",
            icon: Icon::Spark,
            title: "Sparklines",
            subtitle: "Chrome-free trends for tables and KPI cards.",
            about: "No title, axes, gridlines or legend: a thin line, a plot inset just enough for the highlight dots.",
            features: &["Chrome-free", "Min, max and last highlights", "Line, area and bars"],
            variants: vec![
                Variant {
                    name: "Line",
                    build: || Chart::sparkline(1, 1).series(Series::line("cpu", wave(40, 23))),
                    entry: Entry::Reveal(Easing::Linear),
                    code: "Chart::sparkline(120, 28).series(Series::line(\"cpu\", values))",
                },
                Variant {
                    name: "All Highlights",
                    build: || {
                        Chart::sparkline(1, 1)
                            .highlights(Highlights::ALL)
                            .series(Series::area("mem", wave(40, 29)))
                    },
                    entry: Entry::Reveal(Easing::Linear),
                    code: "Chart::sparkline(120, 28)\n    .highlights(Highlights::ALL)\n    .series(Series::area(\"mem\", values))",
                },
                Variant {
                    name: "Bars",
                    build: || Chart::sparkline(1, 1).series(Series::bar("req", wave(24, 31))),
                    entry: RISE,
                    code: "Chart::sparkline(120, 28).series(Series::bar(\"req\", values))",
                },
            ],
        },
        Example {
            section: Section::Features,
            nav: "Axes & Scales",
            icon: Icon::Axes,
            title: "Axes and Scales",
            subtitle: "Linear, logarithmic, time and fixed bounds.",
            about: "Nice-number ticks, labels that rotate or thin instead of overlapping, and axis titles.",
            features: &["Log scale", "Time scale (UTC)", "Fixed bounds", "Axis titles"],
            variants: vec![
                Variant {
                    name: "Log Scale",
                    build: || {
                        Chart::new(1, 1)
                            .title("Users (log)")
                            .y_axis(Axis::new().kind(ScaleKind::Log))
                            .series(Series::line(
                                "users",
                                vec![12.0, 140.0, 1_300.0, 9_800.0, 120_000.0, 2_000_000.0],
                            ))
                    },
                    entry: RISE,
                    code: ".y_axis(Axis::new().kind(ScaleKind::Log))",
                },
                Variant {
                    name: "Time Scale",
                    build: || {
                        let day = 86_400.0;
                        let xs: Vec<f64> = (0..30).map(|i| 1_700_000_000.0 + f64::from(i) * day).collect();
                        Chart::new(1, 1)
                            .title("Daily signups")
                            .x_axis(Axis::new().kind(ScaleKind::Time))
                            .series(Series::line("signups", wave(30, 37)).with_x(xs))
                    },
                    entry: RISE,
                    code: ".x_axis(Axis::new().kind(ScaleKind::Time))\n.series(Series::line(\"signups\", ys).with_x(unix_seconds))",
                },
                Variant {
                    name: "Fixed Bounds",
                    build: || {
                        Chart::new(1, 1)
                            .title("Utilization")
                            .y_axis(Axis::new().min(0.0).max(100.0).title("%"))
                            .series(Series::area("cpu", wave(24, 41)))
                    },
                    entry: RISE,
                    code: ".y_axis(Axis::new().min(0.0).max(100.0).title(\"%\"))",
                },
            ],
        },
        Example {
            section: Section::Features,
            nav: "Multi-Axis",
            icon: Icon::DualAxis,
            title: "Dual Y Axes",
            subtitle: "Two units on one chart: a primary and a secondary y axis.",
            about: "Series measured on AxisId::Secondary get their own domain, ticks, title and number format on the right. Bars on both axes share their groups.",
            features: &[
                "Series::y_axis(AxisId::Secondary)",
                "Chart::y2_axis",
                "Currency and percent formats",
                "Index tooltip across axes",
            ],
            variants: vec![
                Variant {
                    name: "Revenue + Margin",
                    build: revenue_margin,
                    entry: RISE,
                    code: "Chart::new(720, 360)\n    .y_axis(Axis::new().format(NumberFormat::Currency('$')).title(\"revenue\"))\n    .y2_axis(Axis::new().format(NumberFormat::Percent).title(\"margin\"))\n    .series(Series::bar(\"revenue\", revenue))\n    .series(Series::line(\"margin\", margin).y_axis(AxisId::Secondary))",
                },
                Variant {
                    name: "Temperature + Rain",
                    build: || {
                        Chart::new(1, 1)
                            .title("Climate")
                            .categories([
                                "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
                            ])
                            .y_axis(Axis::new().title("rain (mm)"))
                            .y2_axis(Axis::new().title("°C"))
                            .series(Series::bar(
                                "rain",
                                vec![78.0, 60.0, 55.0, 48.0, 40.0, 22.0, 12.0, 18.0, 35.0, 62.0, 80.0, 85.0],
                            ))
                            .series(
                                Series::line(
                                    "temperature",
                                    vec![9.0, 10.0, 13.0, 16.0, 20.0, 24.0, 27.0, 27.0, 23.0, 18.0, 13.0, 10.0],
                                )
                                .y_axis(AxisId::Secondary),
                            )
                    },
                    entry: RISE,
                    code: ".series(Series::bar(\"rain\", rain))\n.series(Series::line(\"temperature\", temp).y_axis(AxisId::Secondary))",
                },
            ],
        },
        Example {
            section: Section::Features,
            nav: "Time Series",
            icon: Icon::Clock,
            title: "Time and Time Series",
            subtitle: "Calendar ticks from seconds or milliseconds; evenly spaced trading days.",
            about: "Axis::time() picks seconds, minutes, hours, days, calendar months or years from the span. Axis::timeseries() spaces points evenly in data order, so weekends and outages take no room.",
            features: &[
                "Axis::time()",
                "Axis::timeseries()",
                "TimeUnit::Milliseconds",
                "Calendar month and year ticks",
            ],
            variants: vec![
                Variant {
                    name: "Year (ms)",
                    build: || {
                        let jan = 1_704_067_200_000.0;
                        let week = 7.0 * 86_400_000.0;
                        let xs: Vec<f64> = (0..52).map(|i| jan + f64::from(i) * week).collect();
                        Chart::new(1, 1)
                            .title("Weekly signups, 2024")
                            .x_axis(Axis::time().time_unit(TimeUnit::Milliseconds))
                            .series(Series::area("signups", wave(52, 83)).with_x(xs))
                    },
                    entry: Entry::Reveal(Easing::CubicOut),
                    code: "Chart::new(720, 360)\n    .x_axis(Axis::time().time_unit(TimeUnit::Milliseconds))\n    .series(Series::area(\"signups\", ys).with_x(unix_millis))",
                },
                Variant {
                    name: "Trading Days",
                    build: trading_days,
                    entry: Entry::Reveal(Easing::CubicOut),
                    code: "Chart::new(720, 360)\n    .x_axis(Axis::timeseries())\n    .series(Series::line(\"close\", prices).with_x(trading_days))",
                },
                Variant {
                    name: "One Day",
                    build: || {
                        let start = 1_704_067_200.0;
                        let xs: Vec<f64> = (0..96).map(|i| start + f64::from(i) * 900.0).collect();
                        Chart::new(1, 1)
                            .title("Requests, 15-minute buckets")
                            .x_axis(Axis::time())
                            .series(Series::line("requests", wave(96, 89)).with_x(xs))
                    },
                    entry: Entry::Reveal(Easing::CubicOut),
                    code: ".x_axis(Axis::time()) // seconds since the epoch",
                },
            ],
        },
        Example {
            section: Section::Features,
            nav: "Axis Styling",
            icon: Icon::Style,
            title: "Axis Styling and Alignment",
            subtitle: "Formats, dashes, borders, tick marks, positions and legends.",
            about: "Chart.js-style axis options: number formats, dashed gridlines, an axis border, tick marks and padding, reversed axes, x on top and y on the right, multiline labels, grace and suggested bounds, centered titles and legends on any side.",
            features: &[
                "NumberFormat presets",
                "grid_dash, border, tick_marks",
                "reverse and position",
                "Legend position and alignment",
            ],
            variants: vec![
                Variant {
                    name: "Formats + Dashes",
                    build: || {
                        Chart::new(1, 1)
                            .title("Monthly active users")
                            .subtitle("compact numbers, 20% grace, dashed grid")
                            .title_align(Align::Center)
                            .y_axis(
                                Axis::new()
                                    .format(NumberFormat::Compact)
                                    .grace(0.2)
                                    .grid_dash(&[4.0, 4.0])
                                    .border(1.0, None, &[])
                                    .tick_marks(5.0, 1.0),
                            )
                            .x_axis(Axis::new().tick_marks(5.0, 1.0))
                            .series(Series::area(
                                "users",
                                vec![1.2e6, 1.5e6, 1.4e6, 2.1e6, 2.6e6, 2.4e6, 3.1e6],
                            ))
                    },
                    entry: RISE,
                    code: ".y_axis(\n    Axis::new()\n        .format(NumberFormat::Compact)\n        .grace(0.2)\n        .grid_dash(&[4.0, 4.0])\n        .border(1.0, None, &[])\n        .tick_marks(5.0, 1.0),\n)",
                },
                Variant {
                    name: "Reversed + Top",
                    build: || {
                        Chart::new(1, 1)
                            .title("Ranking (1 is best)")
                            .legend_position(LegendPosition::Right)
                            .categories(["Week\n1", "Week\n2", "Week\n3", "Week\n4", "Week\n5"])
                            .x_axis(Axis::new().kind(ScaleKind::Categorical).position(AxisPosition::Top))
                            .y_axis(
                                Axis::new()
                                    .reverse(true)
                                    .position(AxisPosition::Right)
                                    .min(1.0)
                                    .max(10.0),
                            )
                            .series(Series::line("team a", vec![5.0, 3.0, 2.0, 2.0, 1.0]))
                            .series(Series::line("team b", vec![8.0, 7.0, 9.0, 6.0, 4.0]))
                    },
                    entry: RISE,
                    code: ".x_axis(Axis::new().position(AxisPosition::Top))\n.y_axis(Axis::new().reverse(true).position(AxisPosition::Right))\n.legend_position(LegendPosition::Right)",
                },
                Variant {
                    name: "Legend Bottom",
                    build: || {
                        deploys()
                            .legend_position(LegendPosition::Bottom)
                            .legend_align(Align::Center)
                            .title_align(Align::Center)
                            .y_axis(Axis::new().suggested_max(30.0))
                    },
                    entry: RISE,
                    code: "deploys()\n    .legend_position(LegendPosition::Bottom)\n    .legend_align(Align::Center)\n    .title_align(Align::Center)",
                },
                Variant {
                    name: "Rotated Labels",
                    build: || {
                        Chart::new(1, 1)
                            .title("Users by region")
                            .categories([
                                "North America",
                                "South America",
                                "Western Europe",
                                "Eastern Europe",
                                "Middle East",
                                "South Asia",
                            ])
                            .x_axis(Axis::new().rotation(30.0, 60.0))
                            .series(Series::bar("users", vec![42.0, 18.0, 35.0, 22.0, 15.0, 28.0]))
                    },
                    entry: RISE,
                    code: ".x_axis(Axis::new().rotation(30.0, 60.0))",
                },
            ],
        },
        Example {
            section: Section::Features,
            nav: "Interactive Legends",
            icon: Icon::Legend,
            title: "Interactive Legends",
            subtitle: "Click an entry to hide or show its series.",
            about: "Legend entries are hit targets. A hidden series stays in the legend, muted and struck through, and leaves the axis domains, bar groups and stacks; the toggle animates with transition_from.",
            features: &[
                "hit_target and toggled",
                "Animated toggles",
                "Wrapping legends",
                "Pie slice toggles",
            ],
            variants: vec![
                Variant {
                    name: "Toggle Series",
                    build: deploys,
                    entry: RISE,
                    code: "if let Some(t @ HitTarget::LegendItem { .. }) = chart.hit_target(x, y) {\n    let next = chart.toggled(&t);\n    let from = next.transition_from(&chart)?;\n    anim = AnimationState::new(from, next.state()?, 0.45, Easing::CubicInOut);\n}",
                },
                Variant {
                    name: "Many Series",
                    build: || {
                        let names = [
                            "North America",
                            "South America",
                            "Western Europe",
                            "Eastern Europe",
                            "Middle East",
                            "South Asia",
                            "East Asia",
                            "Oceania",
                        ];
                        names
                            .iter()
                            .enumerate()
                            .fold(Chart::new(1, 1).title("Users by region"), |c, (i, n)| {
                                c.series(Series::line(*n, wave(12, 50 + i as u64)))
                            })
                    },
                    entry: RISE,
                    code: "// The legend wraps; every row stays clickable.",
                },
                Variant {
                    name: "Hidden at Start",
                    build: || deploys().hidden_series(&[1]),
                    entry: RISE,
                    code: "deploys().hidden_series(&[1])",
                },
                Variant {
                    name: "Pie Slices",
                    build: || {
                        storage()
                            .legend(LegendMode::Show)
                            .series(Series::pie("storage", vec![46.0, 27.0, 14.0, 9.0, 4.0]))
                    },
                    entry: Entry::Rise(Easing::CubicOut),
                    code: "chart.hidden_slices(&[0])",
                },
            ],
        },
        Example {
            section: Section::Features,
            nav: "Tooltips & Hover",
            icon: Icon::Tooltip,
            title: "Tooltips and Hover",
            subtitle: "Translucent cards and hover micro-interactions.",
            about: "Move the pointer over the chart. Index mode lists every series at the hovered x; nearest mode shows one mark. Hovered points grow inside a halo, bars lighten and slices grow; the card stays inside the canvas, off the title, legend and value labels.",
            features: &[
                "TooltipMode::Index and Nearest",
                "Animated hover",
                "Crosshair on lines",
                "Smart placement",
            ],
            variants: vec![
                Variant {
                    name: "Index Mode",
                    build: multi_lines,
                    entry: RISE,
                    code: "let hovered = chart.pointer_at(Some((x, y)));\nanim.retarget(hovered.state()?);\nhovered.render_state_into(anim.state(), &mut scene)?;",
                },
                Variant {
                    name: "Nearest Mode",
                    build: || traffic_bubbles(false),
                    entry: Entry::Rise(Easing::CubicOut),
                    code: "chart.tooltip_mode(TooltipMode::Nearest)",
                },
                Variant {
                    name: "Bars",
                    build: deploys,
                    entry: RISE,
                    code: "deploys().pointer_at(pointer)",
                },
                Variant {
                    name: "Donut Pop-out",
                    build: || {
                        Chart::new(1, 1)
                            .title("Hours by activity")
                            .categories(["Build", "Test", "Docs", "Review"])
                            .series(Series::donut("hours", vec![38.0, 24.0, 6.0, 14.0]).center_text("82", "hours"))
                    },
                    entry: Entry::Rise(Easing::CubicOut),
                    code: "Series::donut(\"hours\", values).center_text(\"82\", \"hours\")",
                },
            ],
        },
        Example {
            section: Section::Features,
            nav: "Direct Data Labels",
            icon: Icon::Labels,
            title: "Direct Data Labels",
            subtitle: "End values and the peak bar, spread so they never overlap.",
            about: "Charts with one to four lines label each line's last value beside an end dot; grouped bars label the tallest bar at its tip.",
            features: &["End-value labels", "Peak bar label", "Overlap-free spreading"],
            variants: vec![
                Variant {
                    name: "End Values",
                    build: multi_lines,
                    entry: RISE,
                    code: "chart.direct_labels(true) // the default",
                },
                Variant {
                    name: "Peak Bar",
                    build: deploys,
                    entry: RISE,
                    code: "// The tallest grouped bar gets its value at the tip.",
                },
                Variant {
                    name: "Labels Off",
                    build: || multi_lines().direct_labels(false),
                    entry: RISE,
                    code: "chart.direct_labels(false)",
                },
            ],
        },
        Example {
            section: Section::Features,
            nav: "Intervals & Formats",
            icon: Icon::Band,
            title: "Intervals and Custom Formats",
            subtitle: "Confidence bands, error bars and your own number format.",
            about: "Series::confidence_band shades p10-p90 under a median line; Series::error_bars and error_margins draw whiskers on bars and points. Intervals widen the axis, ride the entry animation and show in tooltips. NumberFormat::Custom prints ticks, end labels and tooltips with your closure, cut and sanitized so it cannot break the layout.",
            features: &[
                "Confidence bands",
                "Asymmetric and symmetric error bars",
                "Intervals in tooltips",
                "NumberFormat::Custom",
            ],
            variants: vec![
                Variant {
                    name: "Confidence Band",
                    build: latency_band,
                    entry: Entry::Reveal(Easing::CubicInOut),
                    code: "Series::line(\"p50\", p50).confidence_band(p10, p90)\n// ticks: NumberFormat::Custom(Arc::new(|v| format!(\"{v:.0} ms\")))",
                },
                Variant {
                    name: "Error Bars",
                    build: build_times,
                    entry: Entry::Rise(Easing::CubicOut),
                    code: "Series::bar(\"debug\", means).error_margins(sds)",
                },
                Variant {
                    name: "Scatter Errors",
                    build: || {
                        Chart::new(1, 1).title("Measured vs. dose").series(
                            Series::scatter("trial", [2.1, 3.9, 6.2, 7.8, 10.1])
                                .with_x([1.0, 2.0, 3.0, 4.0, 5.0])
                                .error_margins([0.4, 0.6, 0.5, 0.9, 0.7]),
                        )
                    },
                    entry: Entry::Rise(Easing::CubicOut),
                    code: "Series::scatter(\"trial\", ys).with_x(xs).error_margins(errs)",
                },
                Variant {
                    name: "Custom Format",
                    build: || {
                        Chart::new(1, 1)
                            .title("Memory per worker")
                            .categories(QUARTERS)
                            .y_axis(Axis::new().format(NumberFormat::Custom(Arc::new(|v| {
                                if v >= 1024.0 {
                                    format!("{:.1} GiB", v / 1024.0)
                                } else {
                                    format!("{v:.0} MiB")
                                }
                            }))))
                            .series(Series::bar("rss", [512.0, 768.0, 1100.0, 1536.0]))
                    },
                    entry: Entry::Rise(Easing::CubicOut),
                    code: "Axis::new().format(NumberFormat::Custom(Arc::new(|v| {\n    if v >= 1024.0 { format!(\"{:.1} GiB\", v / 1024.0) } else { format!(\"{v:.0} MiB\") }\n})))",
                },
            ],
        },
        Example {
            section: Section::Features,
            nav: "Animations",
            icon: Icon::Animation,
            title: "Animations",
            subtitle: "Entry, reveal, morph and spring transitions.",
            about: "Every chart type animates through ChartState: the host advances an AnimationState once per frame and draws its snapshot into a reused scene. Press replay to run it again.",
            features: &["Entry rise", "Left-to-right reveal", "Dataset morph", "Spring easing"],
            variants: vec![
                Variant {
                    name: "Entry Rise",
                    build: deploys,
                    entry: Entry::Rise(Easing::QuartOut),
                    code: "let mut anim = AnimationState::new(chart.entry_state()?, chart.state()?, 0.7, Easing::QuartOut);\nwhile anim.advance(dt) {\n    chart.render_state_into(anim.state(), &mut scene)?;\n}",
                },
                Variant {
                    name: "Reveal",
                    build: multi_lines,
                    entry: Entry::Reveal(Easing::CubicOut),
                    code: "let from = chart.entry_state()?.with_reveal(0.0);",
                },
                Variant {
                    name: "Morph",
                    build: || {
                        Chart::new(1, 1).title("Daily active users").series(Series::area(
                            "users",
                            vec![20.0, 14.0, 24.0, 17.0, 28.0, f64::NAN, 23.0, 30.0, 26.0, 31.0],
                        ))
                    },
                    entry: Entry::Morph(
                        || {
                            Chart::new(1, 1)
                                .title("Daily active users")
                                .series(Series::area("users", vec![12.0, 18.0, 15.0, 22.0, 19.0, 25.0, 21.0]))
                        },
                        Easing::CubicInOut,
                    ),
                    code: "let from = after.transition_from(&before)?;\nlet anim = AnimationState::new(from, after.state()?, 0.6, Easing::CubicInOut);",
                },
                Variant {
                    name: "Spring",
                    build: deploys,
                    entry: Entry::Rise(Easing::SPRING),
                    code: "AnimationState::new(from, to, 0.8, Easing::SPRING)",
                },
                Variant {
                    name: "Pie Sweep",
                    build: || storage().series(Series::donut("storage", vec![46.0, 27.0, 14.0, 9.0, 4.0])),
                    entry: Entry::Rise(Easing::CubicOut),
                    code: "// Slices at 0 sweep open from 12 o'clock.\nlet from = chart.entry_state()?;",
                },
            ],
        },
        Example {
            section: Section::Features,
            nav: "Stress Test 50k LTTB",
            icon: Icon::Stress,
            title: "Stress Test: 50,000 Points",
            subtitle: "Largest-Triangle-Three-Buckets keeps the shape at 4,096 drawn points.",
            about: "Fifty thousand input points per series are sanitized once and downsampled with LTTB, which keeps the visual extremes; hover, tooltips and animation stay interactive.",
            features: &[
                "50k points per series",
                "LTTB downsampling",
                "Cached sanitization",
                "Interactive hover",
            ],
            variants: vec![
                Variant {
                    name: "Line 50k",
                    build: || {
                        Chart::new(1, 1)
                            .title("Sensor, 50,000 samples")
                            .series(Series::line("sensor", wave(50_000, 61)))
                    },
                    entry: Entry::Reveal(Easing::CubicOut),
                    code: "Series::line(\"sensor\", samples) // 50_000 values",
                },
                Variant {
                    name: "Two Areas 50k",
                    build: || {
                        Chart::new(1, 1)
                            .title("Two sensors, 50,000 samples each")
                            .series(Series::area("a", wave(50_000, 67)))
                            .series(Series::area(
                                "b",
                                wave(50_000, 71).iter().map(|v| v * 0.6).collect::<Vec<_>>(),
                            ))
                    },
                    entry: Entry::Reveal(Easing::CubicOut),
                    code: ".series(Series::area(\"a\", a))\n.series(Series::area(\"b\", b))",
                },
                Variant {
                    name: "Scatter 20k",
                    build: || {
                        let xs: Vec<f64> = noise(73, 20_000).iter().map(|v| v * 100.0).collect();
                        let ys: Vec<f64> = xs
                            .iter()
                            .zip(noise(79, 20_000))
                            .map(|(x, n)| x * 0.5 + n * 40.0)
                            .collect();
                        Chart::new(1, 1)
                            .title("20,000 points")
                            .series(Series::scatter("points", ys).with_x(xs))
                    },
                    entry: Entry::Rise(Easing::CubicOut),
                    code: "Series::scatter(\"points\", ys).with_x(xs) // 20_000 points",
                },
            ],
        },
    ]
}
