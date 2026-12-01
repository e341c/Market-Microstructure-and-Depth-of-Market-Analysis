//! PNG-график бэктеста: свечи, позиции в виде зон TP/SL, маркеры входов/выходов,
//! эквити, просадка и таблица сделок. Диапазон задаётся индексами свечей.

use crate::simulator::{BacktestConfig, BacktestReport, ExitReason, Side, Signal, Trade};
// ВНИМАНИЕ: путь импорта Kline такой же, как в backtest.rs; поправьте под свой крейт.
use market_microstructure::kline::Kline;
use plotters::prelude::*;
use plotters::style::full_palette::{ORANGE, PURPLE};
use std::error::Error;
use std::io;
use std::ops::Range;
use std::path::Path;

/// Настройки графика (диапазон, размер, что показывать).
#[derive(Clone, Debug)]
pub struct BacktestPlotConfig {
    /// Первая свеча окна (индекс в слайсе свечей).
    pub start: usize,
    /// Конец окна, не включительно. usize::MAX = до конца данных.
    pub end: usize,
    /// Ширина картинки в пикселях.
    pub width: u32,
    /// Высота картинки в пикселях.
    pub height: u32,
    /// Рисовать зоны TP/SL (прямоугольники от входа до выхода).
    pub show_zones: bool,
    /// Подписывать маркеры выхода (TP / SL / TIME / REV / END).
    pub show_labels: bool,
    /// Рисовать маркеры самих сигналов (recorded_moves).
    pub show_signals: bool,
    /// Максимум строк в таблице сделок под графиками.
    pub max_table_rows: usize,
    /// Рисовать разворты recorded_moves (вертикальная линия, маркер на close и подпись с change_pct).
    pub show_moves: bool,
}

impl Default for BacktestPlotConfig {
    /// Окно целиком, холст 1800x2800.
    fn default() -> Self {
        Self {
            start: 0,
            end: usize::MAX,
            width: 1800,
            height: 2800,
            show_zones: true,
            show_labels: true,
            show_signals: true,
            max_table_rows: 25,
            show_moves: true,
        }
    }
}

/// Подпись и цвет маркера выхода по причине закрытия.
fn exit_style(reason: ExitReason) -> (&'static str, RGBColor) {
    match reason {
        ExitReason::TakeProfit => ("TP", GREEN),
        ExitReason::StopLoss => ("SL", RED),
        ExitReason::Timeout => ("TIME", ORANGE),
        ExitReason::Reverse => ("REV", PURPLE),
        ExitReason::EndOfData => ("END", RGBColor(128, 128, 128)),
        ExitReason::TrailingStop => ("TRAIL", RGBColor(0, 150, 150)),
    }
}

/// Все причины выхода в порядке легенды.
const ALL_REASONS: [ExitReason; 6] = [
    ExitReason::TakeProfit,
    ExitReason::StopLoss,
    ExitReason::TrailingStop,
    ExitReason::Timeout,
    ExitReason::Reverse,
    ExitReason::EndOfData,
];

/// Диапазон оси Y с отступом: padding = max((max - min) * 5%, minimum_padding).
fn padded_range(values: impl Iterator<Item = f64>, minimum_padding: f64) -> Range<f64> {
    let values: Vec<f64> = values.filter(|v| v.is_finite()).collect();
    if values.is_empty() {
        return -1.0..1.0;
    }
    let min = values.iter().copied().fold(f64::INFINITY, f64::min);
    let max = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let padding = ((max - min).abs() * 0.05).max(minimum_padding);
    (min - padding)..(max + padding)
}

/// Строка с необязательной ценой для таблицы: "-" если уровня не было.
fn opt_price(v: Option<f64>) -> String {
    v.map_or("-".to_string(), |p| format!("{p:.2}"))
}

/// Рисует график бэктеста в PNG.
pub fn plot_backtest_png(
    path: impl AsRef<Path>,
    candles: &[Kline],
    recorded_moves: &[(usize, &str, f64, f64, f64)],
    report: &BacktestReport,
    cfg: &BacktestConfig,
    plot_cfg: &BacktestPlotConfig,
) -> Result<(), Box<dyn Error>> {
    // Кривая эквити строится по одной точке на свечу, длины должны совпадать.
    if candles.len() != report.equity_curve.len() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "candles and equity_curve must have the same length",
        )
        .into());
    }
    // Окно: конец обрезается до длины данных.
    let start = plot_cfg.start;
    let end = plot_cfg.end.min(candles.len());
    if start >= end {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "plot range must satisfy start < end and end <= candles.len()",
        )
        .into());
    }

    let window = &candles[start..end];
    let n = window.len();
    // Ось X: индекс свечи, правая граница не включается.
    let x_range = (start as i32)..(end as i32);

    // Сделки, пересекающие окно: выход не раньше начала и вход раньше конца.
    // Номер сделки (глобальный) сохраняем для таблицы.
    let visible: Vec<(usize, &Trade)> = report
        .trades
        .iter()
        .enumerate()
        .filter(|(_, t)| t.exit_index >= start && t.entry_index < end)
        .collect();

    // Ось цены: по high/low свечей окна.
    let price_range = padded_range(window.iter().flat_map(|c| [c.high, c.low]), 1e-9);
    // Зажимает цену в видимый диапазон оси, чтобы далёкие TP/SL не вылезали за график.
    let clamp_y = |v: f64| v.clamp(price_range.start, price_range.end);

    // Ширина тела свечи в пикселях = 60% от пикселей на свечу, в пределах 1..10.
    let candle_w = (((plot_cfg.width as f64 - 120.0) / n as f64) * 0.6).clamp(1.0, 10.0) as u32;

    // Холст делится по вертикали: цена 50%, эквити 15%, просадка 10%, остальное - таблица.
    let h = plot_cfg.height as i32;
    let price_h = h * 50 / 100;
    let equity_h = h * 15 / 100;
    let dd_h = h * 10 / 100;

    let root =
        BitMapBackend::new(path.as_ref(), (plot_cfg.width, plot_cfg.height)).into_drawing_area();
    root.fill(&WHITE)?;
    let (price_area, rest) = root.split_vertically(price_h);
    let (equity_area, rest) = rest.split_vertically(equity_h);
    let (dd_area, table_area) = rest.split_vertically(dd_h);

    // ---------- 1. Свечи и ордера ----------
    {
        let mut chart = ChartBuilder::on(&price_area)
            .caption("Candles, signals and orders", ("sans-serif", 24))
            .margin(10)
            .x_label_area_size(35)
            .y_label_area_size(90)
            .build_cartesian_2d(x_range.clone(), price_range.clone())?;
        chart
            .configure_mesh()
            .x_desc("Candle index")
            .y_desc("Price")
            .draw()?;

        // Зоны позиций рисуем первыми, чтобы свечи лежали поверх.
        if plot_cfg.show_zones {
            for (_, t) in &visible {
                // Границы зоны по X: от свечи входа до свечи выхода, не короче одной свечи, внутри окна.
                let x0 = (t.entry_index as i32).max(start as i32);
                let x1 = (t.exit_index as i32)
                    .max(t.entry_index as i32 + 1)
                    .min(end as i32);
                let entry = clamp_y(t.entry_price);

                if let Some(tp) = t.tp_price {
                    let tp = clamp_y(tp);
                    // Зона прибыли: от цены входа до тейка.
                    chart.draw_series(std::iter::once(Rectangle::new(
                        [(x0, entry), (x1, tp)],
                        GREEN.mix(0.18).filled(),
                    )))?;
                    // Линия уровня тейка.
                    chart.draw_series(std::iter::once(PathElement::new(
                        vec![(x0, tp), (x1, tp)],
                        GREEN.stroke_width(1),
                    )))?;
                }
                if let Some(sl) = t.sl_price {
                    let sl = clamp_y(sl);
                    // Зона убытка: от цены входа до стопа.
                    chart.draw_series(std::iter::once(Rectangle::new(
                        [(x0, entry), (x1, sl)],
                        RED.mix(0.18).filled(),
                    )))?;
                    // Линия уровня стопа.
                    chart.draw_series(std::iter::once(PathElement::new(
                        vec![(x0, sl), (x1, sl)],
                        RED.stroke_width(1),
                    )))?;
                }
            }
        }

        // Японские свечи: зелёная = рост (close > open), красная = падение.
        chart.draw_series(window.iter().enumerate().map(|(k, c)| {
            CandleStick::new(
                (start + k) as i32,
                c.open,
                c.high,
                c.low,
                c.close,
                GREEN.filled(),
                RED.filled(),
                candle_w,
            )
        }))?;

        // Разворты recorded_moves: вертикальная линия + маркер на close + подпись с change_pct.
        if plot_cfg.show_moves {
            // Разворты, попавшие в окно графика.
            let moves_in_window = || recorded_moves.iter().filter(|m| m.0 >= start && m.0 < end);

            // Вертикальные линии на всю высоту оси цены: цвет по направлению (зелёный = Long, красный = Short).
            for &(index, direction, _, _, _) in moves_in_window() {
                let color = match direction {
                    "down->up" => GREEN,
                    "up->down" => RED,
                    _ => continue,
                };
                chart.draw_series(std::iter::once(PathElement::new(
                    vec![
                        (index as i32, price_range.start),
                        (index as i32, price_range.end),
                    ],
                    color.mix(0.25).stroke_width(1),
                )))?;
            }

            // Маркеры по направлению: отдельная серия на каждое, чтобы работала легенда.
            for (dir_name, color, legend) in [
                ("down->up", GREEN, "Move down->up (Long)"),
                ("up->down", RED, "Move up->down (Short)"),
            ] {
                // Подпись с изменением в %, например "+1.3%"; при show_labels = false пустая.
                let show_labels = plot_cfg.show_labels;
                chart
                    .draw_series(moves_in_window().filter(|m| m.1 == dir_name).map(
                        move |&(index, _, _, _, change_pct)| {
                            // Маркер стоит на цене закрытия свечи, на которой разворот стал известен.
                            let close = candles[index].close;
                            let label = if show_labels {
                                format!("{change_pct:+.1}%")
                            } else {
                                String::new()
                            };
                            EmptyElement::at((index as i32, close))
                                + Circle::new((0, 0), 5, color.filled())
                                + Circle::new((0, 0), 7, BLACK.stroke_width(1))
                                + Text::new(
                                    label,
                                    (9, -9),
                                    ("sans-serif", 14).into_font().color(&color),
                                )
                        },
                    ))?
                    .label(legend)
                    .legend(move |(x, y)| Circle::new((x + 10, y), 5, color.filled()));
            }
        }

        // Линия вход -> выход (только для сделок, целиком попавших в окно); цвет по знаку net PnL.
        for (_, t) in &visible {
            let inside = t.entry_index >= start && t.exit_index < end;
            if !inside {
                continue;
            }
            let color = if t.net_pnl > 0.0 { GREEN } else { RED };
            chart.draw_series(std::iter::once(PathElement::new(
                vec![
                    (t.entry_index as i32, t.entry_price),
                    (t.exit_index as i32, t.exit_price),
                ],
                color.mix(0.8).stroke_width(2),
            )))?;
        }

        // Маркеры входа: Long = треугольник вверх (зелёный), Short = вниз (красный).
        chart
            .draw_series(
                visible
                    .iter()
                    .filter(|(_, t)| {
                        t.side == Side::Long && t.entry_index >= start && t.entry_index < end
                    })
                    .map(|(_, t)| {
                        EmptyElement::at((t.entry_index as i32, t.entry_price))
                            + Polygon::new(vec![(-7, 7), (7, 7), (0, -7)], GREEN.filled())
                    }),
            )?
            .label("Entry long")
            .legend(|(x, y)| {
                Polygon::new(
                    vec![(x + 3, y + 5), (x + 13, y + 5), (x + 8, y - 5)],
                    GREEN.filled(),
                )
            });
        chart
            .draw_series(
                visible
                    .iter()
                    .filter(|(_, t)| {
                        t.side == Side::Short && t.entry_index >= start && t.entry_index < end
                    })
                    .map(|(_, t)| {
                        EmptyElement::at((t.entry_index as i32, t.entry_price))
                            + Polygon::new(vec![(-7, -7), (7, -7), (0, 7)], RED.filled())
                    }),
            )?
            .label("Entry short")
            .legend(|(x, y)| {
                Polygon::new(
                    vec![(x + 3, y - 5), (x + 13, y - 5), (x + 8, y + 5)],
                    RED.filled(),
                )
            });

        // Маркеры выхода: по одной серии на причину (цвет + подпись), чтобы работала легенда.
        for reason in ALL_REASONS {
            let (name, color) = exit_style(reason);
            // Подпись над маркером; при show_labels = false остаётся пустой.
            let label = if plot_cfg.show_labels { name } else { "" };
            chart
                .draw_series(
                    visible
                        .iter()
                        .filter(|(_, t)| {
                            t.exit_reason == reason && t.exit_index >= start && t.exit_index < end
                        })
                        .map(move |(_, t)| {
                            EmptyElement::at((t.exit_index as i32, t.exit_price))
                                + Circle::new((0, 0), 6, color.filled())
                                + Text::new(
                                    label,
                                    (8, -18),
                                    ("sans-serif", 14).into_font().color(&color),
                                )
                        }),
                )?
                .label(format!("Exit {name}"))
                .legend(move |(x, y)| Circle::new((x + 10, y), 5, color.filled()));
        }

        chart
            .configure_series_labels()
            .border_style(BLACK)
            .background_style(WHITE.mix(0.8))
            .draw()?;
    }

    // ---------- 2. Эквити ----------
    {
        let equity = &report.equity_curve[start..end];
        // Диапазон оси: значения окна и стартовый баланс, чтобы базовая линия всегда была видна.
        let range = padded_range(
            equity
                .iter()
                .copied()
                .chain(std::iter::once(cfg.initial_balance)),
            1.0,
        );
        let mut chart = ChartBuilder::on(&equity_area)
            .caption("Equity", ("sans-serif", 20))
            .margin(10)
            .x_label_area_size(35)
            .y_label_area_size(90)
            .build_cartesian_2d(x_range.clone(), range)?;
        chart
            .configure_mesh()
            .x_desc("Candle index")
            .y_desc("Balance")
            .draw()?;
        chart.draw_series(LineSeries::new(
            equity
                .iter()
                .enumerate()
                .map(|(k, &v)| ((start + k) as i32, v)),
            BLUE,
        ))?;
        // Базовая линия = стартовый баланс.
        chart.draw_series(std::iter::once(PathElement::new(
            vec![
                (start as i32, cfg.initial_balance),
                (end as i32, cfg.initial_balance),
            ],
            BLACK.mix(0.5),
        )))?;
    }

    // ---------- 3. Просадка ----------
    {
        // Просадка в % по всей кривой: dd = -(пик - эквити) / пик * 100, пик накапливается с начала данных
        // (стартует со стартового баланса), поэтому окно показывает «настоящую» просадку, а не от начала окна.
        let mut peak = cfg.initial_balance;
        let dd: Vec<f64> = report
            .equity_curve
            .iter()
            .map(|&eq| {
                peak = peak.max(eq);
                if peak > 0.0 {
                    -(peak - eq) / peak * 100.0
                } else {
                    0.0
                }
            })
            .collect();
        let window_dd = &dd[start..end];
        let range = padded_range(window_dd.iter().copied().chain(std::iter::once(0.0)), 0.1);
        let mut chart = ChartBuilder::on(&dd_area)
            .caption("Drawdown, %", ("sans-serif", 20))
            .margin(10)
            .x_label_area_size(35)
            .y_label_area_size(90)
            .build_cartesian_2d(x_range, range)?;
        chart
            .configure_mesh()
            .x_desc("Candle index")
            .y_desc("Percent")
            .draw()?;
        chart.draw_series(
            AreaSeries::new(
                window_dd
                    .iter()
                    .enumerate()
                    .map(|(k, &v)| ((start + k) as i32, v)),
                0.0,
                RED.mix(0.3),
            )
            .border_style(RED),
        )?;
    }

    // ---------- 4. Таблица сделок ----------
    {
        let line_h = 20; // высота строки в пикселях
        let (_, table_h) = table_area.dim_in_pixel();
        // Сколько строк помещается: (высота - заголовок) / высота строки, не больше max_table_rows.
        let fit = ((table_h as i32 - 50) / line_h).max(0) as usize;
        let rows = plot_cfg.max_table_rows.min(fit);
        // Показываем последние `rows` сделок окна.
        let shown = &visible[visible.len().saturating_sub(rows)..];

        let head_style = ("monospace", 16).into_font().color(&BLACK);
        table_area.draw(&Text::new(
            format!(
                "Trades in window: {} (showing last {})",
                visible.len(),
                shown.len()
            ),
            (10, 10),
            head_style.clone(),
        ))?;
        let columns = format!(
            "{:>5} {:<5} {:>8} {:>8} {:>11} {:>11} {:>11} {:>11} {:<5} {:>5} {:>10}",
            "#",
            "side",
            "entry_i",
            "exit_i",
            "entry",
            "exit",
            "TP",
            "SL",
            "exit",
            "bars",
            "net PnL"
        );
        table_area.draw(&Text::new(columns, (10, 10 + line_h), head_style))?;

        for (row, (num, t)) in shown.iter().enumerate() {
            let (reason, _) = exit_style(t.exit_reason);
            let side = match t.side {
                Side::Long => "LONG",
                Side::Short => "SHORT",
            };
            let text = format!(
                "{:>5} {:<5} {:>8} {:>8} {:>11.2} {:>11.2} {:>11} {:>11} {:<5} {:>5} {:>10.2}",
                num,
                side,
                t.entry_index,
                t.exit_index,
                t.entry_price,
                t.exit_price,
                opt_price(t.tp_price),
                opt_price(t.sl_price),
                reason,
                t.bars_held,
                t.net_pnl
            );
            // Строки с прибылью зелёные, с убытком красные.
            let color = if t.net_pnl > 0.0 {
                RGBColor(0, 128, 0)
            } else {
                RGBColor(200, 0, 0)
            };
            table_area.draw(&Text::new(
                text,
                (10, 10 + line_h * (row as i32 + 2)),
                ("monospace", 16).into_font().color(&color),
            ))?;
        }
    }

    root.present()?;
    Ok(())
}
