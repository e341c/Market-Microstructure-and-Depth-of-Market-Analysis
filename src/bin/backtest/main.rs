mod plot;
mod simulator; // подключаем модуль симулятора

use market_microstructure::{
    features::{FeatureConfig, create_features},
    file::load_minute_bars_csv,
};

use crate::{
    plot::{BacktestPlotConfig, plot_backtest_png},
    simulator::{
        Sizing, print_baseline_returns, print_crash_rebound, print_decile_analysis,
        print_excursions, print_extremum_lag, print_forward_returns, print_limit_entry_returns,
        print_near_miss, print_swing_flip, print_swing_validation, print_tail_analysis,
    },
};

fn main() {
    use crate::simulator::{BacktestConfig, Side, Signal, print_report, run_backtest};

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

    // Переводим recorded_moves в сигналы: индекс свечи + сторона (down->up = Long, up->down = Short).
    // Если `index` у вас не usize, добавьте `as usize`.
    let signals: Vec<Signal> = recorded_moves
        .iter()
        .filter_map(|&(index, direction, _, _, _)| {
            Side::from_direction(direction).map(|side| Signal {
                candle_index: index,
                side,
            })
        })
        .collect();

    let bt_config = BacktestConfig {
        take_profit_pct: Some(0.3),
        stop_loss_pct: Some(0.15),
        max_hold_candles: Some(90),
        reverse_on_opposite: true,
        // Эксперимент: при MFE 0.2% переносим стоп в entry + 0.12% (покрывает круговые издержки).
        breakeven_trigger_pct: Some(0.2),
        breakeven_lock_pct: 0.12,
        ..Default::default()
    };

    let report = run_backtest(&candles, &signals, &bt_config);
    print_report(&report);
    print_near_miss(&report, &bt_config);
    // report.equity_curve готова для графика, report.trades для детального разбора.

    // Окно в индексах свечей: 3000..3500. Остальное берётся из Default.
    // let plot_cfg = BacktestPlotConfig {
    //     start: 3000,
    //     end: 3500,
    //     ..Default::default()
    // };
    // plot_backtest_png(
    //     "./backtest.png",
    //     &candles,
    //     &recorded_moves,
    //     &report,
    //     &bt_config,
    //     &plot_cfg,
    // )
    // .expect("cannot plot backtest");

    // print_forward_returns(&candles, &signals, &bt_config, &[1, 5, 15, 30, 60, 90, 240]);
    // print_baseline_returns(&candles, &[1, 5, 15, 30, 60, 90, 240]);

    // print_extremum_lag(&candles, &signals, 20, 3);

    // print_limit_entry_returns(
    //     &candles,
    //     &signals,
    //     &bt_config,
    //     &[0.0, 0.05, 0.1, 0.15, 0.2],
    //     10,
    //     &[15, 30, 60],
    // );

    // // Проверка выравнивания: строка признаков должна указывать на ту же свечу (сверяем close).
    // assert!(
    //     model_features
    //         .iter()
    //         .all(|r| (candles[r.index].close - r.close).abs() < 1e-9),
    //     "FeatureRow.index не совпадает с индексом свечи"
    // );

    // print_excursions(&candles, &signals, 60);
    // print_swing_flip(&candles, &signals, &bt_config);

    // // Те же отрезки, но только для «крупных» разворотов: порог по |last| = квантиль среди всех recorded_moves.
    // let mut abs_last: Vec<f64> = recorded_moves.iter().map(|m| m.2.abs()).collect();
    // abs_last.sort_by(|a, b| a.total_cmp(b));
    // for q in [0.0, 0.5, 0.75, 0.9] {
    //     // Порог = значение на позиции q * (n - 1) отсортированного списка.
    //     let thr = abs_last[((abs_last.len() - 1) as f64 * q) as usize];
    //     let filtered: Vec<Signal> = recorded_moves
    //         .iter()
    //         .filter(|m| m.2.abs() >= thr)
    //         .filter_map(|&(index, direction, ..)| {
    //             Side::from_direction(direction).map(|side| Signal {
    //                 candle_index: index,
    //                 side,
    //             })
    //         })
    //         .collect();
    //     println!(
    //         "--- |last| >= {thr:.2} (топ {:.0}% сигналов) ---",
    //         (1.0 - q) * 100.0
    //     );
    //     print_swing_flip(&candles, &filtered, &bt_config);
    // }

    // Хронологическое разбиение: первые 70% свечей - только для выбора порога, последние 30% - проверка.
    let split = candles.len() * 7 / 10;
    // |last| по разворотам ТОЛЬКО обучающей части, чтобы порог не знал про будущее.
    let mut train_abs: Vec<f64> = recorded_moves
        .iter()
        .filter(|m| m.0 < split)
        .map(|m| m.2.abs())
        .collect();
    train_abs.sort_by(|a, b| a.total_cmp(b));

    for (label, from) in [
        ("вся выборка", 0usize),
        ("только тест (последние 30%)", split),
    ] {
        for q in [0.0, 0.5, 0.75, 0.9] {
            // Порог = значение на позиции q * (n - 1) отсортированного списка обучающей части.
            let thr = train_abs[((train_abs.len() - 1) as f64 * q) as usize];
            let sigs: Vec<Signal> = recorded_moves
                .iter()
                .filter(|m| m.0 >= from && m.2.abs() >= thr)
                .filter_map(|&(index, direction, ..)| {
                    Side::from_direction(direction).map(|side| Signal {
                        candle_index: index,
                        side,
                    })
                })
                .collect();
            println!("--- {label}, |last| >= {thr:.2} (квантиль {q}) ---");
            print_swing_validation(&candles, &sigs, &bt_config, 2000, 3, from);
        }
    }

    // Нормированный размер разворота = |last| / close * 100, то есть % от цены свечи сигнала.
    let norm = |m: &(usize, &str, f64, f64, f64)| m.2.abs() / candles[m.0].close * 100.0;

    // Хронологическое разбиение: порог выбирается только по первым 70% свечей.
    let split = candles.len() * 7 / 10;
    let mut train_norm: Vec<f64> = recorded_moves
        .iter()
        .filter(|m| m.0 < split)
        .map(|m| norm(m))
        .collect();
    train_norm.sort_by(|a, b| a.total_cmp(b));
    // Порог по квантилю q = значение на позиции q * (n - 1) отсортированного списка.
    let thr_at = |q: f64| train_norm[((train_norm.len() - 1) as f64 * q) as usize];

    // 1-2. Плато: соседние квантили должны давать похожую картину.
    for (label, from) in [("вся выборка", 0usize), ("только тест", split)] {
        for q in [0.4, 0.5, 0.6] {
            let thr = thr_at(q);
            let sigs: Vec<Signal> = recorded_moves
                .iter()
                .filter(|m| m.0 >= from && norm(m) >= thr)
                .filter_map(|&(index, direction, ..)| {
                    Side::from_direction(direction).map(|side| Signal {
                        candle_index: index,
                        side,
                    })
                })
                .collect();
            println!("--- {label}, норм. |last| >= {thr:.4}% цены (квантиль {q}) ---");
            print_swing_validation(&candles, &sigs, &bt_config, 2000, 3, from);
        }
    }

    // 4. Полный движок на тестовом куске: вход и разворот по сигналам, весь баланс в позиции, без TP/SL.
    let thr = thr_at(0.5);
    let test_candles = &candles[split..];
    // Индексы сдвигаются на split, потому что срез начинается со свечи split.
    let test_signals: Vec<Signal> = recorded_moves
        .iter()
        .filter(|m| m.0 >= split && norm(m) >= thr)
        .filter_map(|&(index, direction, ..)| {
            Side::from_direction(direction).map(|side| Signal {
                candle_index: index - split,
                side,
            })
        })
        .collect();
    // Те же развороты для графика (с тем же сдвигом индексов).
    let test_moves: Vec<(usize, &str, f64, f64, f64)> = recorded_moves
        .iter()
        .filter(|m| m.0 >= split && norm(m) >= thr)
        .map(|&(i, d, a, b, c)| (i - split, d, a, b, c))
        .collect();

    let flip_cfg = BacktestConfig {
        sizing: Sizing::PercentEquity(100.0), // весь баланс на сделку
        leverage: 1.0,
        take_profit_pct: None,
        stop_loss_pct: None,
        max_hold_candles: None,
        reverse_on_opposite: true, // противоположный сигнал = выход и разворот
        ..Default::default()
    };
    let flip_report = run_backtest(test_candles, &test_signals, &flip_cfg);
    print_report(&flip_report);
    plot_backtest_png(
        "./flip_test.png",
        test_candles,
        &test_moves,
        &flip_report,
        &flip_cfg,
        &BacktestPlotConfig {
            start: 0,
            end: 3000,
            ..Default::default()
        },
    )
    .expect("cannot plot flip backtest");

    for h in [5, 15, 60, 240] {
        // Нормированная разность SMA: sma_difference / close * 100, то есть % от цены.
        print_decile_analysis(
            &candles,
            &model_features,
            "sma_diff %",
            |r| r.sma_difference.map(|d| d / r.close * 100.0),
            h,
            10,
        );
        print_decile_analysis(&candles, &model_features, "roc", |r| r.roc_pct, h, 10);
        print_decile_analysis(
            &candles,
            &model_features,
            "volume roc",
            |r| r.volume_roc_pct,
            h,
            10,
        );
        print_decile_analysis(&candles, &model_features, "rsi", |r| r.rsi, h, 10);
    }

    // Границы корзин: крайние 0.1%, 1%, 5%, 10% с обеих сторон и одна широкая средняя корзина.
    let edges = [0.0, 0.001, 0.01, 0.05, 0.10, 0.90, 0.95, 0.99, 0.999, 1.0];
    for h in [15, 30] {
        print_tail_analysis(
            &candles,
            &model_features,
            "roc",
            |r| r.roc_pct,
            h,
            &edges,
            0.12,
        );
        print_tail_analysis(&candles, &model_features, "rsi", |r| r.rsi, h, &edges, 0.12);
        print_tail_analysis(
            &candles,
            &model_features,
            "sma_diff %",
            |r| r.sma_difference.map(|d| d / r.close * 100.0),
            h,
            &edges,
            0.12,
        );
    }

    // Порог -1.9% это граница крайних 0.1% из прошлого отчёта (зафиксирован числом, не пересчитывается).
    for hold in [15, 30, 60] {
        print_crash_rebound(
            &candles,
            &model_features,
            -1.9,
            hold,
            &[1.0, 5.0, 10.0, 20.0],
        );
    }

    // Сигналы обвала без повторов: первая свеча эпизода, затем пауза `gap` свечей.
    // gap = 60 больше ttl + h (15 + 30 = 45), поэтому окна сделок не пересекаются и n = число эпизодов.
    let gap = 60;
    let mut crash_signals: Vec<Signal> = Vec::new();
    let mut last: Option<usize> = None;
    for r in &model_features {
        // Порог -1.9% зафиксирован числом, как в прошлом тесте.
        if r.roc_pct.map_or(false, |v| v < -1.9) && last.map_or(true, |l| r.index >= l + gap) {
            crash_signals.push(Signal {
                candle_index: r.index,
                side: Side::Long,
            });
            last = Some(r.index);
        }
    }
    println!("независимых эпизодов: {}", crash_signals.len());

    // Выход по рынку: стресс-проскальзывание 10 bps; вход лимиткой maker (2 bps).
    let cfg = BacktestConfig {
        slippage_bps: 10.0,
        ..Default::default()
    };
    print_limit_entry_returns(
        &candles,
        &crash_signals,
        &cfg,
        &[0.0, 0.3, 0.6, 1.0],
        15,
        &[15, 30],
    );
}
