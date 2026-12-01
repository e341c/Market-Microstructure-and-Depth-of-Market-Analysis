mod plot;

use std::{collections::HashMap, ops::Range};

use market_microstructure::{
    features::{self, FeatureConfig, create_features},
    file::load_minute_bars_csv,
    kline::Kline,
};

use crate::plot::{PatternMatch, plot_features_png};

const WINDOW_SIZE: usize = 5;
const TOLERANCE: f64 = 0.1; // Допуск n% нормализованного диапазона
const HORIZONS: [usize; 5] = [15, 30, 60, 120, 180];
const FLAT_THRESHOLD_PCT: f64 = 0.1;
const TOP_PATTERNS: usize = 10;
const ROUND_TRIP_COST_PCT: f64 = 0.2; // Spot, Regular User, без скидки BNB
const TARGET_NET_PROFIT_MULTIPLIER: f64 = 2.0;

type NormalizedWindow = Vec<[f64; 5]>; // open, close, high, low, base_volume

#[derive(Debug, Clone)]
pub struct HorizonOutcome {
    horizon: usize,
    close_return_pct: f64,
    max_favorable_pct: f64,
    max_adverse_pct: f64,
}

#[derive(Debug, Clone)]
pub struct Change {
    occurrence_start: usize,
    trend: String,
    outcomes: Vec<HorizonOutcome>,
}

#[derive(Debug, Clone)]
pub struct Pattern {
    window_normalized: NormalizedWindow,
    source_start: usize,
    source_end: usize,
    open_time_ms: i64,
    end_time_ms: i64,
    occurrence_count: usize,
    matches: Vec<Range<usize>>,
    price_changes: Vec<Change>,
}

// TODO:
// 1. Test new signals
// 2. Create trading strategy based on this new signals
// 3. Add for trading strategy mechanisms for money securing, for example if volume momentom begin to be so high and we still have an open postion
// 4. Paper trading strategy
// 5. ML? For what purpose it can be used here? Maybe for better signal finding?
// 6. Combine my better micromarket algo to find better position opening and closing, maybe
// 7. Better road map
fn main() {
    let path = "./data/kline/klines_1min_all.csv";
    let candles = load_minute_bars_csv(path).expect("Cannot load candles from file");

    let config = FeatureConfig {
        sma1_period: 7,
        sma2_period: 25,
        rsi_period: 14,
        stochastic_k_period: 14,
        stochastic_d_period: 3,
        roc_period: 12,
        momentum_period: 10,
        volume_roc_period: 10,
    };

    let result = create_features(&candles, config).expect("cannot create features");
    let model_features = result.rows;
    let labels = result.signal;
    let positive_signals = labels
        .iter()
        .filter_map(|&signal| signal)
        .filter(|&signal| signal == 1)
        .count();
    let negative_signals = labels
        .iter()
        .filter_map(|&signal| signal)
        .filter(|&signal| signal == 0)
        .count();
    let max_sma_diff = model_features
        .iter()
        .filter_map(|row| row.sma_difference)
        .reduce(f64::max);
    let min_sma_diff = model_features
        .iter()
        .filter_map(|row| row.sma_difference)
        .reduce(f64::min);

    // Нахождение паттернов
    let split_idx = candles.len() * 7 / 10;

    let (train_candles, test_candles) = candles.split_at(split_idx);

    let normalized_windows_train: Vec<NormalizedWindow> = train_candles
        .windows(WINDOW_SIZE)
        .map(normalize_window)
        .collect();

    let normalized_windows_test: Vec<NormalizedWindow> = test_candles
        .windows(WINDOW_SIZE)
        .map(normalize_window)
        .collect();

    let mut plot_matches: Vec<PatternMatch> = Vec::new();
    let mut patterns: Vec<Pattern> = Vec::new();

    let mut buckets: HashMap<(i64, i64), Vec<usize>> = HashMap::new();

    for (index, window) in normalized_windows_train.iter().enumerate() {
        let first = window[0];
        let open_bucket = (first[0] / TOLERANCE).floor() as i64;
        let close_bucket = (first[1] / TOLERANCE).floor() as i64;

        buckets
            .entry((open_bucket, close_bucket))
            .or_default()
            .push(index);
    }

    for (source_start, source_window) in train_candles.windows(WINDOW_SIZE).enumerate() {
        let first = normalized_windows_train[source_start][0];
        let open_bucket = (first[0] / TOLERANCE).floor() as i64;
        let close_bucket = (first[1] / TOLERANCE).floor() as i64;

        let mut match_ranges = Vec::new();
        let mut change_after_pattern_found: Vec<Change> = Vec::new();

        for open_offset in -1..=1 {
            for close_offset in -1..=1 {
                let key = (open_bucket + open_offset, close_bucket + close_offset);

                let Some(candidates) = buckets.get(&key) else {
                    continue;
                };

                for &candidate_start in candidates {
                    if candidate_start <= source_start {
                        continue;
                    }

                    if normalized_windows_match(
                        &normalized_windows_train[source_start],
                        &normalized_windows_train[candidate_start],
                    ) {
                        match_ranges.push(candidate_start..candidate_start + WINDOW_SIZE);
                        let window_end = candidate_start + WINDOW_SIZE;
                        let entry_price = train_candles[window_end - 1].close;
                        let mut outcomes = Vec::new();

                        for horizon in HORIZONS {
                            let target_index = window_end + horizon - 1;

                            // Для этого совпадения данных на таком горизонте уже нет.
                            if target_index >= train_candles.len() {
                                continue;
                            }

                            let future = &train_candles[window_end..=target_index];

                            let max_high = future
                                .iter()
                                .map(|candle| candle.high)
                                .fold(f64::NEG_INFINITY, f64::max);

                            let min_low = future
                                .iter()
                                .map(|candle| candle.low)
                                .fold(f64::INFINITY, f64::min);

                            let close = train_candles[target_index].close;

                            outcomes.push(HorizonOutcome {
                                horizon,
                                close_return_pct: (close - entry_price) / entry_price * 100.0,
                                max_favorable_pct: (max_high - entry_price) / entry_price * 100.0,
                                max_adverse_pct: (min_low - entry_price) / entry_price * 100.0,
                            });
                        }

                        let final_return = outcomes
                            .last()
                            .map(|outcome| outcome.close_return_pct)
                            .unwrap_or(0.0);

                        let trend = if final_return > FLAT_THRESHOLD_PCT {
                            "up"
                        } else if final_return < -FLAT_THRESHOLD_PCT {
                            "down"
                        } else {
                            "flat"
                        };

                        change_after_pattern_found.push(Change {
                            occurrence_start: candidate_start,
                            trend: trend.to_string(),
                            outcomes,
                        });
                    }
                }
            }
        }

        match_ranges.sort_by_key(|range| range.start);

        let occurrence_count = match_ranges.len() + 1;

        if occurrence_count > 10 {
            plot_matches.push(PatternMatch {
                source: source_start..source_start + WINDOW_SIZE,
                matches: match_ranges.clone(),
            });

            patterns.push(Pattern {
                window_normalized: normalized_windows_train[source_start].clone(),
                source_start,
                source_end: source_start + WINDOW_SIZE,
                open_time_ms: train_candles[source_start].open_time_ms,
                end_time_ms: train_candles[source_start + WINDOW_SIZE - 1].close_time_ms,
                occurrence_count,
                matches: match_ranges,
                price_changes: change_after_pattern_found,
            });
        }
    }

    println!("Найдено окон с совпадениями: {}", patterns.len());

    let most_occurred_pattern = patterns
        .iter()
        .max_by_key(|pattern| pattern.occurrence_count)
        .cloned()
        .expect("no pattern found");

    let pattern_ups = most_occurred_pattern
        .price_changes
        .iter()
        .filter(|row| row.trend == "up")
        .count();

    let pattern_downs = most_occurred_pattern
        .price_changes
        .iter()
        .filter(|row| row.trend == "down")
        .count();

    let pattern_flats = most_occurred_pattern
        .price_changes
        .iter()
        .filter(|row| row.trend == "flat")
        .count();

    println!(
        "Самый часто встречаемое окно ids {}-{} время {}-{} pattern: {:?}\n Имеет {:?} UP сигналов, {:?} DOWN сигналов, {:?} FLAT сигналов",
        most_occurred_pattern.source_start,
        most_occurred_pattern.source_end,
        most_occurred_pattern.open_time_ms,
        most_occurred_pattern.end_time_ms,
        most_occurred_pattern.window_normalized,
        pattern_ups,
        pattern_downs,
        pattern_flats,
    );

    // Нахождение сигналов
    // Сколько предыдущих строк образуют "тренд" перед разворотом
    const HISTORY_LEN: usize = 15;
    // Минимальный разворот в процентах относительно последнего значения тренда
    const REVERSAL_PCT: f64 = 1.0;

    // Список найденных разворотов:
    // (индекс строки разворота, направление, последнее значение тренда, текущее значение, изменение в %)
    let recorded_moves: Vec<_> = model_features
        // Скользящие окна: 15 строк тренда + 1 текущая строка (где ищем разворот)
        .windows(HISTORY_LEN + 1)
        .filter_map(|window| {
            // Собираем sma_difference 15 строк истории; если хоть одно None, окно пропускаем
            let previous_values: Vec<f64> = window[..HISTORY_LEN]
                .iter()
                .map(|row| row.sma_difference)
                .collect::<Option<Vec<f64>>>()?;

            // Текущее значение (16-я строка окна); None -> окно пропускаем
            let current = window[HISTORY_LEN].sma_difference?;

            // Последнее значение тренда: от него считаем размер разворота
            let last = previous_values[HISTORY_LEN - 1];

            // Защита от деления на ноль в формуле процентов ниже
            if last == 0.0 {
                return None;
            }

            // Тренд вверх: каждое следующее значение >= предыдущего
            let is_rising = previous_values.windows(2).all(|pair| pair[1] >= pair[0]);

            // Тренд вниз: каждое следующее значение <= предыдущего
            let is_falling = previous_values.windows(2).all(|pair| pair[1] <= pair[0]);

            // Если оба флага равны:
            //  - оба true  -> все значения одинаковы (плоская линия, тренда нет)
            //  - оба false -> значения колеблются вверх-вниз (тренда нет)
            if is_rising == is_falling {
                return None;
            }

            // Изменение текущего значения относительно последнего значения тренда, в %:
            // (текущее - последнее) / |последнее| * 100
            // abs() в знаменателе сохраняет знак изменения при отрицательном last
            let change_pct = (current - last) / last.abs() * 100.0;

            // Разворот: тренд был вверх, а значение упало на REVERSAL_PCT и больше
            // либо тренд был вниз, а значение выросло на REVERSAL_PCT и больше
            let direction = if is_rising && change_pct <= -REVERSAL_PCT {
                "up->down"
            } else if is_falling && change_pct >= REVERSAL_PCT {
                "down->up"
            } else {
                return None;
            };

            // Индекс берём у текущей строки (window[15]), где произошёл разворот
            Some((
                window[HISTORY_LEN].index,
                direction,
                last,
                current,
                change_pct,
            ))
        })
        .collect();

    // Статистика
    println!(
        "sma difference 25% move in 15 candles {}",
        recorded_moves.len()
    );

    println!(
        "свечей: {}, строк признаков: {}, сигналов: {}",
        candles.len(),
        model_features.len(),
        labels.iter().flatten().count(),
    );
    println!("Положительных сигналов: {positive_signals}");
    println!("Отрицательных сигналов: {negative_signals}");
    println!("Максимум SMA difference: {max_sma_diff:?}");
    println!("Минимум SMA difference: {min_sma_diff:?}");

    // Patterns stats
    {
        println!(
            "TEST: WINDOW_SIZE={WINDOW_SIZE}, TOLERANCE={TOLERANCE}, FLAT_THRESHOLD={FLAT_THRESHOLD_PCT}"
        );

        patterns.sort_by(|a, b| b.occurrence_count.cmp(&a.occurrence_count));

        let mut test_changes_by_pattern: HashMap<usize, Vec<Change>> = HashMap::new();

        for pattern in patterns.iter().take(TOP_PATTERNS) {
            let mut test_changes = Vec::new();

            for (test_start, test_window) in normalized_windows_test.iter().enumerate() {
                if !normalized_windows_match(&pattern.window_normalized, test_window) {
                    continue;
                }

                // test_start — индекс внутри test_candles.
                // Переводим его в индекс исходного массива candles.
                let candidate_start = split_idx + test_start;
                let window_end = candidate_start + WINDOW_SIZE;
                let entry_price = candles[window_end - 1].close;
                let mut outcomes = Vec::new();

                for horizon in HORIZONS {
                    let target_index = window_end + horizon - 1;

                    // Считаем только исходы, для которых весь горизонт есть в test.
                    if target_index >= candles.len() {
                        continue;
                    }

                    let future = &candles[window_end..=target_index];

                    let max_high = future
                        .iter()
                        .map(|candle| candle.high)
                        .fold(f64::NEG_INFINITY, f64::max);

                    let min_low = future
                        .iter()
                        .map(|candle| candle.low)
                        .fold(f64::INFINITY, f64::min);

                    let close = candles[target_index].close;

                    outcomes.push(HorizonOutcome {
                        horizon,
                        close_return_pct: (close - entry_price) / entry_price * 100.0,
                        max_favorable_pct: (max_high - entry_price) / entry_price * 100.0,
                        max_adverse_pct: (min_low - entry_price) / entry_price * 100.0,
                    });
                }

                let final_return = outcomes
                    .last()
                    .map(|outcome| outcome.close_return_pct)
                    .unwrap_or(0.0);

                let trend = if final_return > FLAT_THRESHOLD_PCT {
                    "up"
                } else if final_return < -FLAT_THRESHOLD_PCT {
                    "down"
                } else {
                    "flat"
                };

                test_changes.push(Change {
                    occurrence_start: candidate_start,
                    trend: trend.to_string(),
                    outcomes,
                });
            }

            test_changes_by_pattern.insert(pattern.source_start, test_changes);
        }

        for (rank, pattern) in patterns.iter().take(TOP_PATTERNS).enumerate() {
            let test_changes = test_changes_by_pattern
                .get(&pattern.source_start)
                .map(Vec::as_slice)
                .unwrap_or(&[]);

            println!(
                "\nP{}: train-появлений {}, test-совпадений {}",
                rank + 1,
                pattern.occurrence_count,
                test_changes.len(),
            );

            for horizon in HORIZONS {
                let outcomes: Vec<&HorizonOutcome> = test_changes
                    .iter()
                    .filter_map(|change| {
                        change
                            .outcomes
                            .iter()
                            .find(|outcome| outcome.horizon == horizon)
                    })
                    .collect();

                if outcomes.is_empty() {
                    println!("  +{horizon} свечей: нет тестовых данных");
                    continue;
                }

                let mut up_count = 0;
                let mut down_count = 0;
                let mut flat_count = 0;
                let mut returns = Vec::with_capacity(outcomes.len());

                for outcome in &outcomes {
                    let change_pct = outcome.close_return_pct;
                    returns.push(change_pct);

                    if change_pct > FLAT_THRESHOLD_PCT {
                        up_count += 1;
                    } else if change_pct < -FLAT_THRESHOLD_PCT {
                        down_count += 1;
                    } else {
                        flat_count += 1;
                    }
                }

                returns.sort_by(f64::total_cmp);

                let average_return = returns.iter().sum::<f64>() / returns.len() as f64;
                let middle = returns.len() / 2;
                let median_return = if returns.len() % 2 == 0 {
                    (returns[middle - 1] + returns[middle]) / 2.0
                } else {
                    returns[middle]
                };

                let average_favorable = outcomes
                    .iter()
                    .map(|outcome| outcome.max_favorable_pct)
                    .sum::<f64>()
                    / outcomes.len() as f64;

                let average_adverse = outcomes
                    .iter()
                    .map(|outcome| outcome.max_adverse_pct)
                    .sum::<f64>()
                    / outcomes.len() as f64;

                let directional_count = up_count + down_count;

                // Выбираем направление только по train-исходам этого паттерна и горизонта.
                let (train_up, train_down) = pattern
                    .price_changes
                    .iter()
                    .filter_map(|change| {
                        change
                            .outcomes
                            .iter()
                            .find(|outcome| outcome.horizon == horizon)
                    })
                    .fold((0, 0), |(up, down), outcome| {
                        if outcome.close_return_pct > FLAT_THRESHOLD_PCT {
                            (up + 1, down)
                        } else if outcome.close_return_pct < -FLAT_THRESHOLD_PCT {
                            (up, down + 1)
                        } else {
                            (up, down)
                        }
                    });

                let train_signal = if train_up > train_down {
                    Some("UP")
                } else if train_down > train_up {
                    Some("DOWN")
                } else {
                    None
                };

                // ROUND_TRIP_COST_PCT уже включает расходы входа и выхода.
                // Поэтому движение цены должно покрыть расходы плюс целевую чистую прибыль.
                let target_net_pct = TARGET_NET_PROFIT_MULTIPLIER * ROUND_TRIP_COST_PCT;
                let take_profit_pct = ROUND_TRIP_COST_PCT + target_net_pct;

                let strategy_return_text = match train_signal {
                    Some("UP") | Some("DOWN") => {
                        let is_up = train_signal == Some("UP");
                        let mut net_returns = Vec::with_capacity(outcomes.len());
                        let mut take_profit_hits = 0;

                        for outcome in &outcomes {
                            let favorable_move_pct = if is_up {
                                outcome.max_favorable_pct
                            } else {
                                (-outcome.max_adverse_pct).max(0.0)
                            };

                            let gross_return_pct = if favorable_move_pct >= take_profit_pct {
                                take_profit_hits += 1;
                                take_profit_pct
                            } else if is_up {
                                outcome.close_return_pct
                            } else {
                                -outcome.close_return_pct
                            };

                            net_returns.push(gross_return_pct - ROUND_TRIP_COST_PCT);
                        }

                        let average_net =
                            net_returns.iter().sum::<f64>() / net_returns.len() as f64;
                        let profitable = net_returns.iter().filter(|&&r| r > 0.0).count();

                        format!(
                            "TP={take_profit_pct:.3}% gross (net цель {target_net_pct:.3}%); \
             TP достигнут {take_profit_hits}/{} раз; \
             средняя net доходность={average_net:.4}%/сделку; \
             прибыльных после расходов={profitable}/{}",
                            outcomes.len(),
                            outcomes.len(),
                        )
                    }
                    _ => "доходность сделки: нет, train не выбрал UP/DOWN".to_string(),
                };

                // Проверяем заранее выбранное направление на test.
                let test_directional = up_count + down_count;

                let signal_text = match train_signal {
                    Some("UP") if test_directional > 0 => {
                        let correct = up_count;
                        format!(
                            "train-сигнал UP; test-точность {correct}/{test_directional} ({:.1}%)",
                            correct as f64 / test_directional as f64 * 100.0
                        )
                    }
                    Some("DOWN") if test_directional > 0 => {
                        let correct = down_count;
                        format!(
                            "train-сигнал DOWN; test-точность {correct}/{test_directional} ({:.1}%)",
                            correct as f64 / test_directional as f64 * 100.0
                        )
                    }
                    Some(direction) => {
                        format!("train-сигнал {direction}; в test нет направленных исходов")
                    }
                    None => "train не выбрал направление: UP и DOWN поровну".to_string(),
                };

                println!(
                    "  +{horizon:>2} свечей: сигнал={signal_text}; \
                    UP={up_count}, DOWN={down_count}, FLAT={flat_count}, n={}; \
                    средняя доходность цены={average_return:.3}%, \
                    медиана={median_return:.3}%; \
                    средний max рост={average_favorable:.3}%, \
                    средняя max просадка={average_adverse:.3}%; \
                    {strategy_return_text}",
                    outcomes.len(),
                );
            }
        }
    }

    // Отрисовка графика
    let top_patterns = &plot_matches[..plot_matches.len().min(TOP_PATTERNS)];

    println!("Начинаю строить график");
    plot_features_png(
        "patterns.png",
        &model_features,
        &candles,
        &labels,
        2510,
        2570,
        &recorded_moves,
        top_patterns,
        WINDOW_SIZE,
        TOP_PATTERNS,
    )
    .expect("cannot create plot");
    println!("График сохранён");
}

fn windows_match(source: &[Kline], candidate: &[Kline]) -> bool {
    if source.len() != candidate.len() {
        return false;
    }

    let price_min = source
        .iter()
        .map(|c| c.low)
        .chain(candidate.iter().map(|c| c.low))
        .fold(f64::INFINITY, f64::min);

    let price_max = source
        .iter()
        .map(|c| c.high)
        .chain(candidate.iter().map(|c| c.high))
        .fold(f64::NEG_INFINITY, f64::max);

    let volume_min = source
        .iter()
        .map(|c| c.base_volume)
        .chain(candidate.iter().map(|c| c.base_volume))
        .fold(f64::INFINITY, f64::min);

    let volume_max = source
        .iter()
        .map(|c| c.base_volume)
        .chain(candidate.iter().map(|c| c.base_volume))
        .fold(f64::NEG_INFINITY, f64::max);

    source.iter().zip(candidate.iter()).all(|(a, b)| {
        let price_values_match = [
            (
                scale(a.open, price_min, price_max),
                scale(b.open, price_min, price_max),
            ),
            (
                scale(a.close, price_min, price_max),
                scale(b.close, price_min, price_max),
            ),
            (
                scale(a.high, price_min, price_max),
                scale(b.high, price_min, price_max),
            ),
            (
                scale(a.low, price_min, price_max),
                scale(b.low, price_min, price_max),
            ),
        ]
        .iter()
        .all(|(x, y)| (x - y).abs() <= TOLERANCE);

        let volume_matches = (scale(a.base_volume, volume_min, volume_max)
            - scale(b.base_volume, volume_min, volume_max))
        .abs()
            <= TOLERANCE;

        price_values_match && volume_matches
    })
}

fn scale(value: f64, min: f64, max: f64) -> f64 {
    let range = max - min;

    // Если все значения одинаковые, они соответствуют одной точке шкалы.
    if range.abs() < f64::EPSILON {
        0.0
    } else {
        (value - min) / range
    }
}

fn normalize_window(window: &[Kline]) -> NormalizedWindow {
    let price_min = window.iter().map(|c| c.low).fold(f64::INFINITY, f64::min);
    let price_max = window
        .iter()
        .map(|c| c.high)
        .fold(f64::NEG_INFINITY, f64::max);

    let volume_min = window
        .iter()
        .map(|c| c.base_volume)
        .fold(f64::INFINITY, f64::min);
    let volume_max = window
        .iter()
        .map(|c| c.base_volume)
        .fold(f64::NEG_INFINITY, f64::max);

    window
        .iter()
        .map(|c| {
            [
                normalize_value(c.open, price_min, price_max),
                normalize_value(c.close, price_min, price_max),
                normalize_value(c.high, price_min, price_max),
                normalize_value(c.low, price_min, price_max),
                normalize_value(c.base_volume, volume_min, volume_max),
            ]
        })
        .collect()
}

fn normalized_windows_match(a: &NormalizedWindow, b: &NormalizedWindow) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(candle_a, candle_b)| {
            candle_a
                .iter()
                .zip(candle_b)
                .all(|(x, y)| (x - y).abs() <= TOLERANCE)
        })
}

fn normalize_value(value: f64, min: f64, max: f64) -> f64 {
    let range = max - min;

    if range.abs() < f64::EPSILON {
        0.0
    } else {
        (value - min) / range
    }
}
