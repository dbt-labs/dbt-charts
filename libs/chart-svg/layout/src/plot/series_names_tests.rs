    use super::*;
    use std::fmt::Write as _;

    const PLOT: (f64, f64) = (560.0, 300.0);
    const FONT: f64 = 14.0;
    const COLORS: [&str; 6] = [
        "#1f77b4", "#d95f02", "#2a9d5c", "#8e44ad", "#c0392b", "#7f8c8d",
    ];
    const NAMES: [&str; 6] = [
        "North America",
        "EMEA",
        "Self-serve",
        "Rest of world",
        "APAC",
        "LATAM",
    ];

    struct Scene {
        title: &'static str,
        geometry: Vec<Geometry>,
        /// How many names the scene expects to be unlabeled.
        unlabeled: usize,
    }

    /// `n` points from x = 0 to `end` of the plot width, with y from `y(t)` for t in 0..=1.
    fn curve(n: usize, end: f64, y: impl Fn(f64) -> f64) -> Vec<(f64, f64)> {
        (0..n)
            .map(|k| {
                let t = k as f64 / (n - 1) as f64;
                (t * end * PLOT.0, y(t))
            })
            .collect()
    }

    fn lines(paths: Vec<Vec<(f64, f64)>>, title: &'static str) -> Scene {
        Scene {
            title,
            geometry: paths.into_iter().map(|p| Geometry::Line(vec![p])).collect(),
            unlabeled: 0,
        }
    }

    fn scenes() -> Vec<Scene> {
        let wiggle = |t: f64, k: f64| 9.0 * (t * 9.0 + k).sin();
        let two = lines(
            vec![
                curve(12, 1.0, |t| 230.0 - 150.0 * t + wiggle(t, 0.0)),
                curve(12, 1.0, |t| 70.0 + 150.0 * t + wiggle(t, 2.0)),
            ],
            "two-crossing",
        );
        let five = lines(
            (0..5)
                .map(|k| {
                    let (a, b) = (
                        [40.0, 100.0, 170.0, 230.0, 280.0][k],
                        150.0 + 12.0 * k as f64,
                    );
                    curve(12, 1.0, move |t| {
                        a + (b - a) * t.powf(1.5) + wiggle(t, k as f64)
                    })
                })
                .collect(),
            "five-lines",
        );
        let converge = lines(
            (0..3)
                .map(|k| {
                    let a = [40.0, 150.0, 260.0][k];
                    curve(12, 1.0, move |t| {
                        a + (150.0 - a) * t.powi(2) + wiggle(t, k as f64) * (1.0 - t)
                    })
                })
                .collect(),
            "converge-end",
        );
        let early = lines(
            vec![
                curve(12, 1.0, |t| 90.0 + 60.0 * t + wiggle(t, 1.0)),
                curve(12, 0.6, |t| 200.0 - 40.0 * t + wiggle(t, 3.0)),
                curve(12, 1.0, |t| 260.0 - 30.0 * t + wiggle(t, 5.0)),
            ],
            "early-end",
        );
        let xs: Vec<f64> = (0..=10).map(|k| f64::from(k) * PLOT.0 / 10.0).collect();
        let thickness = |k: usize, x: f64| {
            let t = x / PLOT.0;
            match k {
                0 => 90.0 + 30.0 * (t * 6.0).sin(),
                1 => 60.0 - 25.0 * t,
                2 => 9.0 + 3.0 * (t * 5.0).sin(),
                3 => 50.0 + 20.0 * t,
                _ => 1.5,
            }
        };
        let mut tops = vec![PLOT.1; xs.len()];
        let geometry = (0..5)
            .map(|k| {
                Geometry::Band(
                    xs.iter()
                        .enumerate()
                        .map(|(i, &x)| {
                            let lo = tops[i];
                            tops[i] -= thickness(k, x);
                            (x, tops[i], lo)
                        })
                        .collect(),
                )
            })
            .collect();
        let area = Scene {
            title: "stacked-area",
            geometry,
            unlabeled: 2,
        };
        let packed = lines(
            (0..6)
                .map(|k| {
                    curve(12, 1.0, move |t| {
                        150.0 + 4.0 * k as f64 + 2.0 * (t * 7.0 + k as f64).sin()
                    })
                })
                .collect(),
            "no-room",
        );
        vec![two, five, converge, early, area, packed]
    }

    fn text_width(fonts: &measure::FontBook, text: &str) -> f64 {
        fonts
            .measure(text, "'Inter Variable', Inter", FONT)
            .expect("name measures")
    }

    fn render(scene: &Scene, outcomes: &[Outcome]) -> String {
        let (left, top) = (40.0, 20.0);
        let mut svg = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"640\" height=\"360\" viewBox=\"0 0 640 360\" font-family=\"Inter, sans-serif\" font-size=\"{FONT}\"><rect width=\"640\" height=\"360\" fill=\"#fff\"/>");
        let _ = write!(svg, "<text x=\"{left}\" y=\"14\" font-size=\"11\" fill=\"#555\">{}</text><g transform=\"translate({left} {top})\"><rect width=\"{}\" height=\"{}\" fill=\"none\" stroke=\"#ddd\"/>", scene.title, PLOT.0, PLOT.1);
        let mut small = vec![];
        for (k, g) in scene.geometry.iter().enumerate() {
            let color = COLORS[k];
            match g {
                Geometry::Line(runs) => {
                    for p in runs {
                        let pts: Vec<String> =
                            p.iter().map(|(x, y)| format!("{x:.1},{y:.1}")).collect();
                        let _ = write!(svg, "<polyline points=\"{}\" fill=\"none\" stroke=\"{color}\" stroke-width=\"2\"/>", pts.join(" "));
                    }
                }
                Geometry::Band(r) => {
                    let up: Vec<String> = r
                        .iter()
                        .map(|(x, hi, _)| format!("{x:.1},{hi:.1}"))
                        .collect();
                    let down: Vec<String> = r
                        .iter()
                        .rev()
                        .map(|(x, _, lo)| format!("{x:.1},{lo:.1}"))
                        .collect();
                    let _ = write!(svg, "<polygon points=\"{} {}\" fill=\"{color}\" fill-opacity=\"0.35\" stroke=\"{color}\" stroke-width=\"0.5\"/>", up.join(" "), down.join(" "));
                }
            }
            match &outcomes[k] {
                Outcome::Placed(spot) | Outcome::Collides(spot) => {
                    let b = spot.b;
                    let collides = matches!(outcomes[k], Outcome::Collides(_));
                    let (stroke, dash) = if collides {
                        ("#e00", "")
                    } else {
                        ("#888", " stroke-dasharray=\"2 2\"")
                    };
                    let _ = write!(svg, "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" fill=\"none\" stroke=\"{stroke}\" stroke-width=\"0.75\"{dash}/>", b.x1, b.y1, b.x2 - b.x1, b.y2 - b.y1);
                    match &spot.glyphs {
                        Some(glyphs) => {
                            for (c, (g, _)) in NAMES[k].chars().zip(glyphs) {
                                let _ = write!(svg, "<text transform=\"translate({:.2} {:.2}) rotate({:.2})\" text-anchor=\"middle\" fill=\"{color}\" font-weight=\"400\">{c}</text>", g.at.0, g.at.1, g.angle);
                            }
                        }
                        None => {
                            let _ = write!(svg, "<text x=\"{:.1}\" y=\"{:.1}\" fill=\"{color}\" font-weight=\"400\">{}</text>", b.x1, b.y2 - 3.0, NAMES[k]);
                        }
                    }
                }
                Outcome::TooThin => small.push(NAMES[k]),
                Outcome::Thin => {}
            }
        }
        svg.push_str("</g>");
        if !small.is_empty() {
            let _ = write!(svg, "<text x=\"{left}\" y=\"350\" font-size=\"11\" fill=\"#555\">Too small to label: {}</text>", small.join(", "));
        }
        svg.push_str("</svg>");
        svg
    }

    /// The bend scenes for setting the curve threshold: each named line of a scene, drawn straight
    /// and along its line, with the stretch's measured bend.
    fn bend_scenes() -> Vec<Scene> {
        let mut seed = 7_u64;
        let mut noise = move || {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            ((seed >> 33) as f64 / f64::from(u32::MAX >> 1)) - 0.5
        };
        let noisy: Vec<(f64, f64)> = (0..40)
            .map(|k| {
                let t = f64::from(k) / 39.0;
                (t * PLOT.0, 210.0 - 90.0 * t + 16.0 * noise())
            })
            .collect();
        let pi = std::f64::consts::PI;
        vec![
            lines(
                vec![curve(24, 1.0, |t| 250.0 - 140.0 * t.powf(1.6))],
                "slow-rise",
            ),
            lines(
                vec![curve(24, 1.0, |t| 230.0 - 110.0 * (pi * t).sin())],
                "shallow-arc",
            ),
            lines(
                vec![curve(24, 1.0, |t| 240.0 - 180.0 * (pi * t).sin())],
                "rounder-arc",
            ),
            lines(
                vec![curve(24, 1.0, |t| {
                    250.0 - 190.0 / (1.0 + (-9.0 * (t - 0.5)).exp())
                })],
                "s-curve",
            ),
            lines(
                vec![curve(48, 1.0, |t| {
                    250.0 - 200.0 * (-((t - 0.5) / 0.1).powi(2)).exp()
                })],
                "steep-hump",
            ),
            lines(
                vec![curve(48, 1.0, |t| {
                    250.0 - 160.0 * (-((t - 0.5) / 0.2).powi(2)).exp()
                })],
                "medium-hump",
            ),
            lines(
                vec![curve(24, 1.0, |t| 280.0 - 260.0 * (pi * t).sin().powi(3))],
                "tight-arc",
            ),
            lines(
                vec![curve(24, 1.0, |t| {
                    220.0 - 100.0 * t + 9.0 * (t * 9.0).sin()
                })],
                "wiggly-rise",
            ),
            lines(
                vec![(0..=28)
                    .map(|k| {
                        (
                            f64::from(k) * PLOT.0 / 28.0,
                            if k % 2 == 0 { 170.0 } else { 130.0 },
                        )
                    })
                    .collect()],
                "sawtooth",
            ),
            lines(vec![noisy], "noisy"),
        ]
    }

    /// Each glyph edge of `name`: the width of every prefix, from 0 to the whole name.
    fn edges(fonts: &measure::FontBook, name: &str) -> Vec<f64> {
        let chars: Vec<char> = name.chars().collect();
        (0..=chars.len())
            .map(|i| text_width(fonts, &chars[..i].iter().collect::<String>()))
            .collect()
    }

    /// One name at one spot above its line: its bend along the smooth, whether it curves, and an
    /// SVG of the spot, the name set straight on the left and along its line on the right, with
    /// the smooth it follows dashed.
    fn spot_svg(
        scene: &Scene,
        owner: usize,
        x: f64,
        fonts: &measure::FontBook,
    ) -> Option<(curve::Bend, bool, String)> {
        let name = NAMES[owner];
        let width = text_width(fonts, name);
        let mut paths = String::new();
        for (k, g) in scene.geometry.iter().enumerate() {
            let Geometry::Line(runs) = g else {
                panic!("bend scenes are lines");
            };
            for p in runs {
                let pts: Vec<String> = p.iter().map(|(x, y)| format!("{x:.1},{y:.1}")).collect();
                let _ = write!(paths, "<polyline points=\"{}\" fill=\"none\" stroke=\"{}\" stroke-width=\"2\" stroke-linejoin=\"round\"/>", pts.join(" "), COLORS[k]);
            }
        }
        let Geometry::Line(runs) = &scene.geometry[owner] else {
            panic!("bend scenes are lines");
        };
        let run = &runs[0];
        let y = lerp_at(run, x);
        // The ink box clears the line by `LINE_PAD + NAME_GAP`; the baseline sits `FONT - ascent`
        // over the box bottom.
        let d = LINE_PAD + NAME_GAP + FONT - (0.8 * FONT).round();
        let smooth = curve::SMOOTH_FONT_SIZES * FONT;
        let chain = curve::Chain::new(run);
        let bend = curve::bend(&curve::stretch(&chain, x, width, smooth)?, FONT / 2.0);
        let curves = curve::gentle(&bend, FONT);
        let along = curve::drawn(&chain, x, width + 4.0, FONT)?;
        let base = curve::offset(&along, d + curve::lift(&chain, &along));
        let guide: Vec<String> = along
            .iter()
            .map(|(x, y)| format!("{x:.1},{y:.1}"))
            .collect();
        let chars: Vec<char> = name.chars().collect();
        let mids: Vec<f64> = edges(fonts, name)
            .windows(2)
            .map(|w| (w[0] + w[1]) / 2.0 - width / 2.0)
            .collect();
        let color = COLORS[owner];
        let (vw, vh) = (width + 120.0, 110.0);
        let (x0, y0) = (x - vw / 2.0, y - 70.0);
        let flat: Vec<(f64, f64)> = (0..=(width + 4.0).ceil() as usize)
            .map(|i| (x - width / 2.0 - 2.0 + i as f64, y))
            .collect();
        let straight = |lift: f64| {
            format!(
                "<text x=\"{:.1}\" y=\"{:.1}\" fill=\"{color}\">{name}</text>",
                x - width / 2.0,
                y - d - lift
            )
        };
        let mut svg = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" viewBox=\"0 0 {w} {h}\" font-family=\"Inter, sans-serif\" font-size=\"{FONT}\"><rect width=\"100%\" height=\"100%\" fill=\"#fff\"/>", w = 2.0 * vw + 20.0, h = vh);
        for (side, new) in [(0.0, false), (vw + 20.0, true)] {
            let _ = write!(svg, "<svg x=\"{side}\" width=\"{vw}\" height=\"{vh}\" viewBox=\"{x0:.1} {y0:.1} {vw} {vh}\" overflow=\"hidden\">{paths}");
            if !new {
                svg.push_str(&straight(0.0));
            } else if !curves {
                svg.push_str(&straight(curve::lift(&chain, &flat)));
            } else {
                let _ = write!(svg, "<polyline points=\"{}\" fill=\"none\" stroke=\"#999\" stroke-width=\"1\" stroke-dasharray=\"3 3\"/>", guide.join(" "));
                for (c, g) in chars.iter().zip(curve::glyphs(&base, &mids)?) {
                    let c = if *c == ' ' {
                        "&#160;".to_string()
                    } else {
                        c.to_string()
                    };
                    let _ = write!(svg, "<text transform=\"translate({:.2} {:.2}) rotate({:.2})\" text-anchor=\"middle\" fill=\"{color}\">{c}</text>", g.at.0, g.at.1, g.angle);
                }
            }
            svg.push_str("</svg>");
        }
        svg.push_str("</svg>");
        Some((bend, curves, svg))
    }

    #[test]
    fn bend_scenes_measure_every_spot_that_fits_and_dump_straight_and_curved_svgs_on_request() {
        let fonts = measure::FontBook::load_dir(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../src/dbt_charts/core/render/fonts"
        ))
        .expect("shipped fonts load");
        let dir = std::env::var_os("SERIES_NAME_CURVE_DIR").map(std::path::PathBuf::from);
        let mut index =
            String::from("id\tscene\tname\tturning_deg\tmin_radius_font_sizes\tcurves\n");
        for scene in bend_scenes() {
            for (owner, name) in NAMES.iter().enumerate().take(scene.geometry.len()) {
                for (k, share) in [0.25, 0.5, 0.75].into_iter().enumerate() {
                    // A spot too near its line's ends has no stretch to measure.
                    let Some((bend, curves, svg)) = spot_svg(&scene, owner, share * PLOT.0, &fonts)
                    else {
                        continue;
                    };
                    assert!(bend.turning >= 0.0 && bend.min_radius > 0.0, "{bend:?}");
                    let id = format!("{}-{}-{}", scene.title, owner, k + 1);
                    let _ = writeln!(
                        index,
                        "{id}\t{}\t{}\t{:.1}\t{:.2}\t{curves}",
                        scene.title,
                        name,
                        bend.turning.to_degrees(),
                        bend.min_radius / FONT
                    );
                    if let Some(dir) = &dir {
                        std::fs::create_dir_all(dir).expect("fixture dir");
                        std::fs::write(dir.join(format!("{id}.svg")), svg)
                            .expect("fixture written");
                    }
                }
            }
        }
        if let Some(dir) = &dir {
            std::fs::write(dir.join("spots.tsv"), index).expect("index written");
        }
    }

    #[test]
    fn every_scene_places_each_labelable_name_and_dumps_svgs_on_request() {
        let fonts = measure::FontBook::load_dir(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../src/dbt_charts/core/render/fonts"
        ))
        .expect("shipped fonts load");
        let widths: Vec<f64> = NAMES.iter().map(|n| text_width(&fonts, n)).collect();
        let dir = std::env::var_os("SERIES_NAME_FIXTURE_DIR").map(std::path::PathBuf::from);
        for scene in scenes() {
            {
                let names: Vec<Name> = scene
                    .geometry
                    .iter()
                    .enumerate()
                    .map(|(owner, g)| Name {
                        owner,
                        size: (widths[owner], FONT),
                        text: NAMES[owner].into(),
                        edges: edges(&fonts, NAMES[owner]),
                        geometry: match g {
                            Geometry::Line(p) => Geometry::Line(p.clone()),
                            Geometry::Band(r) => Geometry::Band(r.clone()),
                        },
                        one_ink: true, prefer_x: None,
                    })
                    .collect();
                let field = Field {
                    plot: PLOT,
                    obstacles: vec![],
                    paths: vec![],
                    hover_scale: vec![],
                };
                let out = SeriesNames::of(&names, &field).place(true);
                let unlabeled = out
                    .iter()
                    .filter(|o| matches!(o, Outcome::Thin | Outcome::TooThin))
                    .count();
                assert_eq!(unlabeled, scene.unlabeled, "{}: {out:?}", scene.title);
                if let Some(dir) = &dir {
                    std::fs::create_dir_all(dir).expect("fixture dir");
                    std::fs::write(
                        dir.join(format!("{}.svg", scene.title)),
                        render(&scene, &out),
                    )
                    .expect("fixture written");
                }
            }
        }
    }
