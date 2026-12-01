//! PNG plotting helpers for the generated technical indicators.

use market_microstructure::features::FeatureRow;
use market_microstructure::kline::Kline;
use plotters::coord::Shift;
use plotters::coord::types::{RangedCoordf64, RangedCoordi32};
use plotters::prelude::*;
use plotters::style::full_palette::{ORANGE, PURPLE};
use std::error::Error;
use std::io;
use std::ops::Range;
use std::path::Path;

pub struct PatternMatch {
    /// Позиции в `rows`: начало включено, конец исключён.
    pub source: Range<usize>,
    pub matches: Vec<Range<usize>>,
}

/// Draw a dashboard for a slice of feature rows and save it as PNG.
pub fn plot_features_png(
    path: impl AsRef<Path>,
    rows: &[FeatureRow],
    candles: &[Kline],
    signals: &[Option<u8>],
    start: usize,
    end: usize,
    recorded_moves: &[(usize, &str, f64, f64, f64)],
    pattern_matches: &[PatternMatch],
    WINDOW_SIZE: usize,
    MAX_PATTERNS: usize,
) -> Result<(), Box<dyn Error>> {
    if rows.len() != signals.len() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "rows and signals must have the same length",
        )
        .into());
    }

    if start >= end || end > rows.len() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "plot range must satisfy start < end and end <= rows.len()",
        )
        .into());
    }

    let selected = &rows[start..end];
    let selected_signals = &signals[start..end];

    let x_start = selected.first().expect("non-empty range").index as i32;
    let x_end = selected.last().expect("non-empty range").index as i32 + 1;
    let x_range = x_start..x_end;

    let price_range = padded_range(
        selected.iter().flat_map(|row| {
            [Some(row.close), row.sma1, row.sma2, row.ema1, row.ema2]
                .into_iter()
                .flatten()
        }),
        1.0,
    );

    let roc_range = padded_range(selected.iter().filter_map(|row| row.roc_pct), 1.0);
    let volume_roc_range = padded_range(selected.iter().filter_map(|row| row.volume_roc_pct), 1.0);
    let momentum_range = padded_range(selected.iter().filter_map(|row| row.momentum), 1.0);
    let volume_momentum_range =
        padded_range(selected.iter().filter_map(|row| row.volume_momentum), 0.01);
    let sma_difference_range =
        padded_range(selected.iter().filter_map(|row| row.sma_difference), 1.0);

    // Ten panels: the pattern comparison panel is the last one.
    let root = BitMapBackend::new(path.as_ref(), (2600, 2600)).into_drawing_area();
    root.fill(&WHITE)?;
    let panels = root.split_evenly((10, 1));

    // Close, moving averages, and strategy signals.
    {
        let mut chart = ChartBuilder::on(&panels[0])
            .caption("Close, SMA / EMA and signals", ("sans-serif", 24))
            .margin(10)
            .x_label_area_size(35)
            .y_label_area_size(90)
            .build_cartesian_2d(x_range.clone(), price_range.clone())?;

        chart
            .configure_mesh()
            .x_desc("Candle index")
            .y_desc("Price")
            .draw()?;

        chart
            .draw_series(LineSeries::new(
                selected.iter().map(|row| (row.index as i32, row.close)),
                BLACK,
            ))?
            .label("Close")
            .legend(|(x, y)| PathElement::new(vec![(x, y), (x + 22, y)], BLACK));

        chart
            .draw_series(LineSeries::new(
                selected
                    .iter()
                    .filter_map(|row| row.sma1.map(|value| (row.index as i32, value))),
                BLUE,
            ))?
            .label("SMA1")
            .legend(|(x, y)| PathElement::new(vec![(x, y), (x + 22, y)], BLUE));

        chart
            .draw_series(LineSeries::new(
                selected
                    .iter()
                    .filter_map(|row| row.sma2.map(|value| (row.index as i32, value))),
                RED,
            ))?
            .label("SMA2")
            .legend(|(x, y)| PathElement::new(vec![(x, y), (x + 22, y)], RED));

        chart
            .draw_series(LineSeries::new(
                selected
                    .iter()
                    .filter_map(|row| row.ema1.map(|value| (row.index as i32, value))),
                CYAN,
            ))?
            .label("EMA1")
            .legend(|(x, y)| PathElement::new(vec![(x, y), (x + 22, y)], CYAN));

        chart
            .draw_series(LineSeries::new(
                selected
                    .iter()
                    .filter_map(|row| row.ema2.map(|value| (row.index as i32, value))),
                MAGENTA,
            ))?
            .label("EMA2")
            .legend(|(x, y)| PathElement::new(vec![(x, y), (x + 22, y)], MAGENTA));

        // chart
        //     .draw_series(
        //         selected
        //             .iter()
        //             .zip(selected_signals)
        //             .filter_map(|(row, signal)| {
        //                 (*signal == Some(1)).then_some((row.index as i32, row.close))
        //             })
        //             .map(|point| TriangleMarker::new(point, 6, GREEN.filled())),
        //     )?
        //     .label("Buy (1)")
        //     .legend(|(x, y)| TriangleMarker::new((x + 11, y), 6, GREEN.filled()));

        // chart
        //     .draw_series(
        //         selected
        //             .iter()
        //             .zip(selected_signals)
        //             .filter_map(|(row, signal)| {
        //                 (*signal == Some(0)).then_some((row.index as i32, row.close))
        //             })
        //             .map(|point| Circle::new(point, 5, RED.filled())),
        //     )?
        //     .label("Sell (0)")
        //     .legend(|(x, y)| Circle::new((x + 11, y), 5, RED.filled()));

        chart.configure_series_labels().border_style(BLACK).draw()?;
    }

    // RSI.
    {
        let mut chart = ChartBuilder::on(&panels[1])
            .caption("RSI", ("sans-serif", 20))
            .margin(10)
            .x_label_area_size(35)
            .y_label_area_size(90)
            .build_cartesian_2d(x_range.clone(), 0.0..100.0)?;

        chart
            .configure_mesh()
            .x_desc("Candle index")
            .y_desc("RSI")
            .draw()?;

        chart.draw_series(LineSeries::new(
            selected
                .iter()
                .filter_map(|row| row.rsi.map(|value| (row.index as i32, value))),
            BLUE,
        ))?;

        chart.draw_series([
            PathElement::new(vec![(x_start, 30.0), (x_end, 30.0)], RED.mix(0.5)),
            PathElement::new(vec![(x_start, 70.0), (x_end, 70.0)], RED.mix(0.5)),
        ])?;
    }

    // Stochastic oscillator.
    {
        let mut chart = ChartBuilder::on(&panels[2])
            .caption("Stochastic %K / %D", ("sans-serif", 20))
            .margin(10)
            .x_label_area_size(35)
            .y_label_area_size(90)
            .build_cartesian_2d(x_range.clone(), 0.0..100.0)?;

        chart
            .configure_mesh()
            .x_desc("Candle index")
            .y_desc("Percent")
            .draw()?;

        chart
            .draw_series(LineSeries::new(
                selected
                    .iter()
                    .filter_map(|row| row.stochastic_k.map(|value| (row.index as i32, value))),
                BLUE,
            ))?
            .label("%K")
            .legend(|(x, y)| PathElement::new(vec![(x, y), (x + 22, y)], BLUE));

        chart
            .draw_series(LineSeries::new(
                selected
                    .iter()
                    .filter_map(|row| row.stochastic_d.map(|value| (row.index as i32, value))),
                RED,
            ))?
            .label("%D")
            .legend(|(x, y)| PathElement::new(vec![(x, y), (x + 22, y)], RED));

        chart.draw_series([
            PathElement::new(vec![(x_start, 20.0), (x_end, 20.0)], BLACK.mix(0.3)),
            PathElement::new(vec![(x_start, 80.0), (x_end, 80.0)], BLACK.mix(0.3)),
        ])?;

        chart.configure_series_labels().border_style(BLACK).draw()?;
    }

    draw_single_indicator(
        &panels[3],
        selected,
        x_range.clone(),
        roc_range,
        "Price ROC",
        "Percent",
        IndicatorValue::FromRow(Box::new(|row: &FeatureRow| row.roc_pct)),
        BLUE,
    )?;

    draw_single_indicator(
        &panels[4],
        selected,
        x_range.clone(),
        volume_roc_range,
        "Volume ROC",
        "Percent",
        IndicatorValue::FromRow(Box::new(|row: &FeatureRow| row.volume_roc_pct)),
        GREEN,
    )?;

    draw_single_indicator(
        &panels[5],
        selected,
        x_range.clone(),
        momentum_range,
        "Price momentum",
        "Price change",
        IndicatorValue::FromRow(Box::new(|row: &FeatureRow| row.momentum)),
        BLUE,
    )?;

    draw_single_indicator(
        &panels[6],
        selected,
        x_range.clone(),
        volume_momentum_range,
        "Volume momentum",
        "Volume change",
        IndicatorValue::FromRow(Box::new(|row: &FeatureRow| row.volume_momentum)),
        GREEN,
    )?;

    // SMA difference and recorded reversals.
    {
        let mut chart = ChartBuilder::on(&panels[7])
            .caption("SMA1 - SMA2 difference", ("sans-serif", 20))
            .margin(10)
            .x_label_area_size(35)
            .y_label_area_size(90)
            .build_cartesian_2d(x_range.clone(), sma_difference_range)?;

        chart
            .configure_mesh()
            .x_desc("Candle index")
            .y_desc("Price units")
            .draw()?;

        chart.draw_series(LineSeries::new(
            selected
                .iter()
                .filter_map(|row| row.sma_difference.map(|value| (row.index as i32, value))),
            PURPLE,
        ))?;

        let first_visible_index = selected.first().unwrap().index;
        let last_visible_index = selected.last().unwrap().index;

        chart.draw_series(recorded_moves.iter().filter_map(
            |&(index, direction, _previous, current, _change_pct)| {
                if index < first_visible_index || index > last_visible_index {
                    return None;
                }

                let color = match direction {
                    "down->up" => GREEN,
                    "up->down" => RED,
                    _ => return None,
                };

                Some(Circle::new((index as i32, current), 4, color.filled()))
            },
        ))?;

        chart.draw_series(std::iter::once(PathElement::new(
            vec![(x_start, 0.0), (x_end, 0.0)],
            BLACK.mix(0.5),
        )))?;
    }

    // Свечи и объём для выбранного диапазона.
    {
        // Связываем строки графика со свечами по индексу.
        let selected_candles: Vec<_> = selected
            .iter()
            .filter_map(|row| candles.get(row.index).map(|candle| (row.index, candle)))
            .collect();

        if selected_candles.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "no candles found for the selected feature rows",
            )
            .into());
        }

        let price_min = selected_candles
            .iter()
            .map(|(_, candle)| candle.low)
            .fold(f64::INFINITY, f64::min);
        let price_max = selected_candles
            .iter()
            .map(|(_, candle)| candle.high)
            .fold(f64::NEG_INFINITY, f64::max);

        let price_padding = ((price_max - price_min).abs() * 0.05).max(1.0);
        let price_range = (price_min - price_padding)..(price_max + price_padding);

        let volume_max = selected_candles
            .iter()
            .map(|(_, candle)| candle.base_volume)
            .fold(0.0, f64::max)
            .max(f64::EPSILON);

        let mut chart = ChartBuilder::on(&panels[8])
            .caption("Candles and volume", ("sans-serif", 20))
            .margin(10)
            .x_label_area_size(35)
            .y_label_area_size(70)
            .right_y_label_area_size(70)
            .build_cartesian_2d(x_range.clone(), price_range)?
            .set_secondary_coord(x_range.clone(), 0.0..volume_max * 1.1);

        chart
            .configure_mesh()
            .x_desc("Candle index")
            .y_desc("Price")
            .draw()?;

        chart
            .configure_secondary_axes()
            .y_desc("Base volume")
            .draw()?;

        chart.draw_series(selected_candles.iter().map(|(index, candle)| {
            CandleStick::new(
                *index as i32,
                candle.open,
                candle.high,
                candle.low,
                candle.close,
                GREEN.filled(),
                RED.filled(),
                10, 
            )
        }))?;

        chart.draw_secondary_series(selected_candles.iter().map(|(index, candle)| {
            Rectangle::new(
                [
                    (*index as i32, 0.0),
                    (*index as i32 + 1, candle.base_volume),
                ],
                BLUE.mix(0.25).filled(),
            )
        }))?;
    }

    // Bottom panel: actual OHLC candles, grouped by source pattern.
    {
        let shown_patterns = &pattern_matches[..pattern_matches.len().min(MAX_PATTERNS)];

        // Для каждого паттерна рисуем два окна: исходное и одно совпадение.
        let group_width = 2 * WINDOW_SIZE as i32 + 4;
        let max_x = (shown_patterns.len() as i32 * group_width).max(1);

        let mut chart = ChartBuilder::on(&panels[9])
            .caption(
                "Pattern: source and one historical match",
                ("sans-serif", 20),
            )
            .margin(10)
            .x_label_area_size(35)
            .y_label_area_size(60)
            .build_cartesian_2d(0..max_x, -0.15..1.2)?;

        chart
            .configure_mesh()
            .disable_x_mesh()
            .x_desc("Each pair: source window and one match")
            .y_desc("Normalized price")
            .draw()?;

        for (pattern_number, pattern) in shown_patterns.iter().enumerate() {
            let Some(example_range) = pattern.matches.first() else {
                continue;
            };

            let windows = [(&pattern.source, true), (example_range, false)];

            for (window_number, (range, is_source)) in windows.iter().enumerate() {
                if range.start >= range.end || range.end > candles.len() {
                    continue;
                }

                let window = &candles[(*range).clone()];
                if window.len() != WINDOW_SIZE {
                    continue;
                }

                let price_min = window.iter().map(|c| c.low).fold(f64::INFINITY, f64::min);
                let price_max = window
                    .iter()
                    .map(|c| c.high)
                    .fold(f64::NEG_INFINITY, f64::max);
                let span = price_max - price_min;

                let normalize = |value: f64| {
                    if span.abs() < f64::EPSILON {
                        0.5
                    } else {
                        (value - price_min) / span
                    }
                };

                let x0 = pattern_number as i32 * group_width
                    + window_number as i32 * (WINDOW_SIZE as i32 + 1);
                let x1 = x0 + WINDOW_SIZE as i32;

                let color = if *is_source { BLUE } else { PURPLE };
                let background = if *is_source {
                    ORANGE.mix(0.18)
                } else {
                    PURPLE.mix(0.14)
                };

                chart.draw_series(std::iter::once(Rectangle::new(
                    [(x0, 0.0), (x1, 1.0)],
                    background.filled(),
                )))?;

                chart.draw_series(window.iter().enumerate().map(|(position, candle)| {
                    CandleStick::new(
                        x0 + position as i32,
                        normalize(candle.open),
                        normalize(candle.high),
                        normalize(candle.low),
                        normalize(candle.close),
                        color.filled(),
                        color.filled(),
                        8,
                    )
                }))?;

                let label = if *is_source {
                    format!(
                        "P{} source: {} occurrences",
                        pattern_number + 1,
                        pattern.matches.len() + 1
                    )
                } else {
                    format!("P{} example at {}", pattern_number + 1, range.start)
                };

                chart.draw_series(std::iter::once(Text::new(
                    label,
                    (x0, 1.08),
                    ("sans-serif", 13).into_font(),
                )))?;
            }
        }
    }

    root.present()?;
    Ok(())
}

enum IndicatorValue<'a> {
    FromRow(Box<dyn Fn(&FeatureRow) -> Option<f64> + 'a>),
    Values(Vec<f64>),
}

fn draw_single_indicator<DB>(
    area: &DrawingArea<DB, Shift>,
    rows: &[FeatureRow],
    x_range: Range<i32>,
    y_range: Range<f64>,
    title: &str,
    y_desc: &str,
    value: IndicatorValue<'_>,
    color: RGBColor,
) -> Result<(), Box<dyn Error>>
where
    DB: DrawingBackend,
    DB::ErrorType: Error + Send + Sync + 'static,
{
    let mut chart = ChartBuilder::on(area)
        .caption(title, ("sans-serif", 20))
        .margin(10)
        .x_label_area_size(35)
        .y_label_area_size(90)
        .build_cartesian_2d(x_range, y_range)?;

    chart
        .configure_mesh()
        .x_desc("Candle index")
        .y_desc(y_desc)
        .draw()?;

    let points = match &value {
        IndicatorValue::FromRow(f) => rows
            .iter()
            .filter_map(|row| f(row).map(|y| (row.index as i32, y)))
            .collect::<Vec<_>>(),
        IndicatorValue::Values(values) => rows
            .iter()
            .zip(values.iter())
            .map(|(row, y)| (row.index as i32, *y))
            .collect::<Vec<_>>(),
    };

    chart.draw_series(LineSeries::new(points, color))?;
    Ok(())
}

fn draw_normalized_window<DB>(
    chart: &mut ChartContext<'_, DB, Cartesian2d<RangedCoordi32, RangedCoordf64>>,
    rows: &[FeatureRow],
    range: &Range<usize>,
    style: ShapeStyle,
    label: String,
) -> Result<(), Box<dyn Error>>
where
    DB: DrawingBackend,
    DB::ErrorType: Error + Send + Sync + 'static,
{
    if range.start >= range.end || range.end > rows.len() {
        return Ok(());
    }

    let window = &rows[range.clone()];
    let min = window
        .iter()
        .map(|row| row.close)
        .fold(f64::INFINITY, f64::min);
    let max = window
        .iter()
        .map(|row| row.close)
        .fold(f64::NEG_INFINITY, f64::max);
    let span = max - min;

    let points = window
        .iter()
        .enumerate()
        .map(|(position, row)| {
            let y = if span.abs() < f64::EPSILON {
                0.5
            } else {
                (row.close - min) / span
            };
            (position as i32, y)
        })
        .collect::<Vec<_>>();

    chart
        .draw_series(LineSeries::new(points, style))?
        .label(label)
        .legend(move |(x, y)| PathElement::new(vec![(x, y), (x + 22, y)], style));

    Ok(())
}

fn padded_range(values: impl Iterator<Item = f64>, minimum_padding: f64) -> Range<f64> {
    let values: Vec<f64> = values.filter(|value| value.is_finite()).collect();

    if values.is_empty() {
        return -1.0..1.0;
    }

    let min = values.iter().copied().fold(f64::INFINITY, f64::min);
    let max = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let padding = ((max - min).abs() * 0.05).max(minimum_padding);

    (min - padding)..(max + padding)
}
