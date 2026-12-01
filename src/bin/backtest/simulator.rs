//! Бэктест-движок для сигналов разворота `recorded_moves` на OHLCV-свечах.
//! Работает на f64, потому что `Kline` хранит цены в f64.

// ВНИМАНИЕ: поправьте путь импорта под ваш крейт, если Kline лежит в другом модуле.
use market_microstructure::{features::FeatureRow, kline::Kline};

/// Сторона позиции.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Long,
    Short,
}

impl Side {
    /// Переводит строку направления из `recorded_moves` в сторону сделки:
    /// "down->up" -> Long, "up->down" -> Short, всё остальное -> None.
    pub fn from_direction(direction: &str) -> Option<Self> {
        match direction {
            "down->up" => Some(Side::Long),
            "up->down" => Some(Side::Short),
            _ => None,
        }
    }

    /// Знак стороны: +1 для Long, -1 для Short.
    /// Через него все формулы (PnL, уровни TP/SL, проскальзывание) пишутся один раз для обеих сторон.
    fn sign(self) -> f64 {
        match self {
            Side::Long => 1.0,
            Side::Short => -1.0,
        }
    }
}

/// Торговый сигнал: на какой свече (по индексу в слайсе свечей) случился разворот и в какую сторону торговать.
#[derive(Clone, Copy, Debug)]
pub struct Signal {
    /// Индекс свечи, на закрытии которой сигнал стал известен.
    pub candle_index: usize,
    /// Сторона, в которую нужно открыть позицию.
    pub side: Side,
}

/// Как считать размер позиции.
#[derive(Clone, Copy, Debug)]
pub enum Sizing {
    /// Фиксированный объём в котируемой валюте (например, 1000 USDT на сделку).
    FixedQuote(f64),
    /// Процент от текущего баланса (например, 10.0 = 10% баланса на сделку).
    PercentEquity(f64),
}

/// Кто выигрывает, если в одной свече задеты и TP, и SL (порядок внутри свечи по OHLC неизвестен).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SameBarPolicy {
    /// Пессимистично: считаем, что первым сработал стоп.
    StopFirst,
    /// Оптимистично: считаем, что первым сработал тейк.
    TakeProfitFirst,
}

/// Причина закрытия сделки.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExitReason {
    TakeProfit,
    StopLoss,
    /// Позиция продержалась `max_hold_candles` свечей.
    Timeout,
    /// Пришёл сигнал в обратную сторону.
    Reverse,
    /// Данные закончились, позиция закрыта принудительно.
    EndOfData,
    /// Стоп сработал после переноса (безубыток или трейлинг).
    TrailingStop,
}

/// Все настройки движка в одном месте (удобно для перебора параметров).
#[derive(Clone, Debug)]
pub struct BacktestConfig {
    /// Стартовый баланс в котируемой валюте.
    pub initial_balance: f64,
    /// Способ расчёта размера позиции.
    pub sizing: Sizing,
    /// Максимальное плечо: номинал позиции не больше `balance * leverage`.
    pub leverage: f64,
    /// Тейк-профит в % от цены входа (None = без тейка).
    pub take_profit_pct: Option<f64>,
    /// Стоп-лосс в % от цены входа (None = без стопа).
    pub stop_loss_pct: Option<f64>,
    /// Максимум свечей в позиции (None = без ограничения).
    pub max_hold_candles: Option<usize>,
    /// Комиссия taker в базисных пунктах (1 bps = 0.01%).
    pub taker_fee_bps: f64,
    /// Комиссия maker в базисных пунктах.
    pub maker_fee_bps: f64,
    /// Проскальзывание рыночных исполнений в bps (всегда против нас).
    pub slippage_bps: f64,
    /// Если true, тейк считается лимитным ордером: maker-комиссия и без проскальзывания.
    pub tp_is_maker: bool,
    /// Порядок срабатывания TP/SL внутри одной свечи.
    pub same_bar_policy: SameBarPolicy,
    /// Если true, сигнал в обратную сторону закрывает позицию и разворачивает её.
    pub reverse_on_opposite: bool,
    /// Пауза после закрытия позиции: сколько свечей игнорировать новые сигналы.
    pub cooldown_candles: usize,
    /// Порог MFE (в % от входа), при достижении которого стоп переносится в безубыток. None = выключено.
    pub breakeven_trigger_pct: Option<f64>,
    /// Куда переносим стоп: entry * (1 + sign * lock%). Круговые издержки (2 taker + 2 проскальзывания) = 0.12%.
    pub breakeven_lock_pct: f64,
    /// Дистанция трейлинг-стопа от лучшей цены в %. None = выключено.
    pub trailing_distance_pct: Option<f64>,
    /// Трейлинг включается, когда MFE достиг этого значения в %.
    pub trailing_activation_pct: f64,
}

impl Default for BacktestConfig {
    /// Значения-заглушки: подберите под свои данные.
    /// Комиссии соответствуют базовому тарифу Binance USDT-M futures (taker 0.05%, maker 0.02%), проверьте свой тариф.
    fn default() -> Self {
        Self {
            initial_balance: 10_000.0,
            sizing: Sizing::PercentEquity(10.0),
            leverage: 1.0,
            take_profit_pct: Some(0.5),
            stop_loss_pct: Some(0.3),
            max_hold_candles: Some(60),
            taker_fee_bps: 5.0,
            maker_fee_bps: 2.0,
            slippage_bps: 1.0,
            tp_is_maker: true,
            same_bar_policy: SameBarPolicy::StopFirst,
            reverse_on_opposite: false,
            cooldown_candles: 0,
            breakeven_trigger_pct: None,
            breakeven_lock_pct: 0.12,
            trailing_distance_pct: None,
            trailing_activation_pct: 0.15,
        }
    }
}

/// Закрытая сделка.
#[derive(Clone, Debug)]
pub struct Trade {
    pub side: Side,
    pub entry_index: usize,
    pub exit_index: usize,
    pub entry_time_ms: i64,
    pub exit_time_ms: i64,
    pub entry_price: f64,
    pub exit_price: f64,
    /// Абсолютный уровень тейка, выставленный при входе (None = тейка не было). Нужен для графика.
    pub tp_price: Option<f64>,
    /// Абсолютный уровень стопа, выставленный при входе (None = стопа не было). Нужен для графика.
    pub sl_price: Option<f64>,
    /// Количество базового актива.
    pub qty: f64,
    /// Номинал на входе (entry_price * qty).
    pub notional: f64,
    /// PnL до комиссий.
    pub gross_pnl: f64,
    /// Сумма комиссий входа и выхода.
    pub fees: f64,
    /// Чистый PnL = gross_pnl - fees.
    pub net_pnl: f64,
    /// Доходность сделки в % от номинала.
    pub return_pct: f64,
    /// Сколько свечей позиция была открыта (свеча входа = 0).
    pub bars_held: usize,
    pub exit_reason: ExitReason,
    /// Максимальная благоприятная excursion в % от входа (>= 0). Включает свечу выхода.
    pub mfe_pct: f64,
    /// Максимальная неблагоприятная excursion в % от входа (<= 0).
    pub mae_pct: f64,
}

/// Итоговая статистика прогона.
#[derive(Clone, Debug, Default)]
pub struct Stats {
    pub total_trades: usize,
    pub wins: usize,
    pub losses: usize,
    pub longs: usize,
    pub shorts: usize,
    /// Доля прибыльных сделок в %.
    pub win_rate_pct: f64,
    pub gross_pnl: f64,
    pub total_fees: f64,
    pub net_pnl: f64,
    pub final_balance: f64,
    /// Доходность за весь период в % от стартового баланса.
    pub return_pct: f64,
    /// Profit factor = сумма прибылей / |сумма убытков| (inf, если убытков нет).
    pub profit_factor: f64,
    /// Средний чистый PnL на сделку.
    pub avg_net_pnl: f64,
    /// Максимальная просадка кривой эквити в %.
    pub max_drawdown_pct: f64,
    pub exits_tp: usize,
    pub exits_sl: usize,
    pub exits_timeout: usize,
    pub exits_reverse: usize,
    pub exits_end: usize,
    pub exits_trailing: usize,
}

/// Результат прогона: сделки, кривая эквити (по одной точке на свечу, готова для графика) и статистика.
#[derive(Clone, Debug)]
pub struct BacktestReport {
    pub trades: Vec<Trade>,
    pub equity_curve: Vec<f64>,
    pub stats: Stats,
}

/// Открытая позиция (внутреннее состояние движка).
#[derive(Clone, Debug)]
struct Position {
    side: Side,
    entry_index: usize,
    entry_time_ms: i64,
    /// Цена входа с учётом проскальзывания.
    entry_price: f64,
    qty: f64,
    notional: f64,
    /// Комиссия, уже списанная при входе.
    entry_fee: f64,
    /// Абсолютный уровень стопа (None = нет).
    sl_price: Option<f64>,
    /// Абсолютный уровень тейка (None = нет).
    tp_price: Option<f64>,
    /// Лучшая цена с момента входа (Long: max high, Short: min low). Для MFE и трейлинга.
    mfe_price: f64,
    /// Худшая цена с момента входа (Long: min low, Short: max high). Для MAE.
    mae_price: f64,
    /// Был ли стоп перенесён (безубыток или трейлинг).
    sl_moved: bool,
}

/// Внутреннее состояние движка на время прогона.
struct Engine<'a> {
    cfg: &'a BacktestConfig,
    /// Реализованный баланс (после всех закрытых сделок и уплаченных комиссий).
    balance: f64,
    position: Option<Position>,
    trades: Vec<Trade>,
    /// Индекс свечи последнего выхода (для cooldown).
    last_exit_index: Option<usize>,
}

impl<'a> Engine<'a> {
    fn new(cfg: &'a BacktestConfig) -> Self {
        Self {
            cfg,
            balance: cfg.initial_balance,
            position: None,
            trades: Vec::new(),
            last_exit_index: None,
        }
    }

    /// Комиссия в деньгах: номинал * bps / 10_000.
    fn fee(&self, notional: f64, bps: f64) -> f64 {
        notional * bps / 10_000.0
    }

    /// Доля проскальзывания (bps -> доля): slippage_bps / 10_000.
    fn slip(&self) -> f64 {
        self.cfg.slippage_bps / 10_000.0
    }

    /// Открывает позицию по `open` свечи `c` как taker.
    fn open(&mut self, side: Side, index: usize, c: &Kline) {
        let s = side.sign();

        // Цена входа: Long покупает дороже (+slip), Short продаёт дешевле (-slip).
        let entry_price = c.open * (1.0 + s * self.slip());

        // Желаемый номинал по выбранному способу сайзинга.
        let wanted = match self.cfg.sizing {
            Sizing::FixedQuote(q) => q,
            Sizing::PercentEquity(p) => self.balance * p / 100.0,
        };
        // Ограничение плечом: номинал не больше balance * leverage.
        let notional = wanted.min(self.balance * self.cfg.leverage);
        if !(notional.is_finite() && notional > 0.0 && entry_price > 0.0) {
            return;
        }

        // Количество базового актива = номинал / цена входа.
        let qty = notional / entry_price;
        // Комиссия входа (всегда taker) списывается сразу.
        let entry_fee = self.fee(notional, self.cfg.taker_fee_bps);
        self.balance -= entry_fee;

        // Уровни: стоп против позиции (entry * (1 - s * sl%)), тейк по позиции (entry * (1 + s * tp%)).
        let sl_price = self
            .cfg
            .stop_loss_pct
            .map(|p| entry_price * (1.0 - s * p / 100.0));
        let tp_price = self
            .cfg
            .take_profit_pct
            .map(|p| entry_price * (1.0 + s * p / 100.0));

        self.position = Some(Position {
            side,
            entry_index: index,
            entry_time_ms: c.open_time_ms,
            entry_price,
            qty,
            notional,
            entry_fee,
            sl_price,
            tp_price,
            mfe_price: entry_price,
            mae_price: entry_price,
            sl_moved: false,
        });
    }

    /// Закрывает позицию. `raw_price` - цена до проскальзывания, `is_maker` - лимитное исполнение.
    fn close(
        &mut self,
        raw_price: f64,
        index: usize,
        time_ms: i64,
        reason: ExitReason,
        is_maker: bool,
    ) {
        let Some(pos) = self.position.take() else {
            return;
        };
        let s = pos.side.sign();

        // Цена выхода: Long продаёт дешевле (-slip), Short покупает дороже (+slip); лимитка без проскальзывания.
        let exit_price = if is_maker {
            raw_price
        } else {
            raw_price * (1.0 - s * self.slip())
        };

        // Валовый PnL = (выход - вход) * qty * знак стороны.
        let gross_pnl = (exit_price - pos.entry_price) * pos.qty * s;
        // Комиссия выхода считается от номинала на цене выхода.
        let exit_bps = if is_maker {
            self.cfg.maker_fee_bps
        } else {
            self.cfg.taker_fee_bps
        };
        let exit_fee = self.fee(exit_price * pos.qty, exit_bps);
        // Комиссия входа уже списана с баланса при открытии, поэтому здесь вычитаем только комиссию выхода.
        self.balance += gross_pnl - exit_fee;

        // Суммарные комиссии и чистый PnL сделки (для отчёта).
        let fees = pos.entry_fee + exit_fee;
        let net_pnl = gross_pnl - fees;

        self.trades.push(Trade {
            side: pos.side,
            entry_index: pos.entry_index,
            exit_index: index,
            entry_time_ms: pos.entry_time_ms,
            exit_time_ms: time_ms,
            entry_price: pos.entry_price,
            exit_price,
            qty: pos.qty,
            notional: pos.notional,
            gross_pnl,
            fees,
            net_pnl,
            // Доходность сделки в % от номинала.
            return_pct: net_pnl / pos.notional * 100.0,
            bars_held: index - pos.entry_index,
            exit_reason: reason,
            tp_price: pos.tp_price,
            sl_price: pos.sl_price,
            // MFE% = s * (лучшая - вход) / вход * 100 (>= 0); MAE% = s * (худшая - вход) / вход * 100 (<= 0).
            mfe_pct: s * (pos.mfe_price - pos.entry_price) / pos.entry_price * 100.0,
            mae_pct: s * (pos.mae_price - pos.entry_price) / pos.entry_price * 100.0,
        });
        self.last_exit_index = Some(index);
    }

    /// Проверяет выходы по свече `c`: TP/SL по high/low, затем таймаут по закрытию.
    /// Если позиция жива, подтягивает стоп (безубыток / трейлинг); новый стоп действует со следующей свечи.
    fn check_exit(&mut self, index: usize, c: &Kline) {
        // Обновляем экстремумы позиции этой свечой (нужны для MFE/MAE и трейлинга).
        if let Some(p) = self.position.as_mut() {
            let s = p.side.sign();
            // Благоприятный экстремум свечи: high для Long, low для Short.
            let fav = if s > 0.0 { c.high } else { c.low };
            // Неблагоприятный экстремум свечи: low для Long, high для Short.
            let adv = if s > 0.0 { c.low } else { c.high };
            // s * (fav - best) > 0 значит, что новый экстремум лучше прежнего.
            if s * (fav - p.mfe_price) > 0.0 {
                p.mfe_price = fav;
            }
            // s * (adv - worst) < 0 значит, что новый экстремум хуже прежнего.
            if s * (adv - p.mae_price) < 0.0 {
                p.mae_price = adv;
            }
        }

        let Some(pos) = self.position.clone() else {
            return;
        };
        let s = pos.side.sign();

        // Неблагоприятный и благоприятный экстремумы свечи.
        let adverse = if s > 0.0 { c.low } else { c.high };
        let favorable = if s > 0.0 { c.high } else { c.low };

        // Стоп задет, если s * (adverse - sl) <= 0 (Long: low <= sl; Short: high >= sl).
        let sl_hit = pos.sl_price.map_or(false, |sl| s * (adverse - sl) <= 0.0);
        // Тейк задет, если s * (favorable - tp) >= 0 (Long: high >= tp; Short: low <= tp).
        let tp_hit = pos.tp_price.map_or(false, |tp| s * (favorable - tp) >= 0.0);

        // Если задеты оба уровня, победитель определяется политикой.
        let take_stop = sl_hit && (!tp_hit || self.cfg.same_bar_policy == SameBarPolicy::StopFirst);

        if take_stop {
            let sl = pos.sl_price.unwrap();
            // Гэп: если свеча открылась за стопом, исполняемся по open. Long: min(sl, open); Short: max(sl, open).
            let fill = if s > 0.0 {
                sl.min(c.open)
            } else {
                sl.max(c.open)
            };
            // Причина зависит от того, переносился ли стоп.
            let reason = if pos.sl_moved {
                ExitReason::TrailingStop
            } else {
                ExitReason::StopLoss
            };
            self.close(fill, index, c.close_time_ms, reason, false);
            return;
        }
        if tp_hit {
            let tp = pos.tp_price.unwrap();
            // Гэп в нашу пользу: лимитка исполняется по open. Long: max(tp, open); Short: min(tp, open).
            let fill = if s > 0.0 {
                tp.max(c.open)
            } else {
                tp.min(c.open)
            };
            self.close(
                fill,
                index,
                c.close_time_ms,
                ExitReason::TakeProfit,
                self.cfg.tp_is_maker,
            );
            return;
        }

        // Таймаут: число свечей с момента входа (свеча входа = 0).
        let bars_held = index - pos.entry_index;
        if self.cfg.max_hold_candles.map_or(false, |m| bars_held >= m) {
            self.close(c.close, index, c.close_time_ms, ExitReason::Timeout, false);
            return;
        }

        // Позиция жива: подтягиваем стоп (действует со следующей свечи, чтобы не заглядывать внутрь этой).
        self.update_stop();
    }

    /// Переносит стоп в безубыток и/или подтягивает трейлинг. Стоп только улучшается, назад не двигается.
    fn update_stop(&mut self) {
        // Копия ссылки на конфиг, чтобы не конфликтовать с заимствованием позиции.
        let cfg = self.cfg;
        let Some(p) = self.position.as_mut() else {
            return;
        };
        let s = p.side.sign();
        // MFE в % = s * (лучшая цена - вход) / вход * 100.
        let mfe_pct = s * (p.mfe_price - p.entry_price) / p.entry_price * 100.0;

        let mut candidate: Option<f64> = None;
        // Безубыток: после порога стоп = entry * (1 + s * lock%).
        if let Some(trigger) = cfg.breakeven_trigger_pct {
            if mfe_pct >= trigger {
                candidate = Some(p.entry_price * (1.0 + s * cfg.breakeven_lock_pct / 100.0));
            }
        }
        // Трейлинг: после активации стоп = лучшая цена * (1 - s * дистанция%).
        if let Some(dist) = cfg.trailing_distance_pct {
            if mfe_pct >= cfg.trailing_activation_pct {
                let trail = p.mfe_price * (1.0 - s * dist / 100.0);
                // Из двух кандидатов берём более жёсткий (ближе к цене): s * (c - trail) >= 0.
                candidate = Some(match candidate {
                    Some(c) if s * (c - trail) >= 0.0 => c,
                    _ => trail,
                });
            }
        }
        if let Some(new_sl) = candidate {
            // Стоп только подтягивается: s * (new - cur) > 0 (Long: выше, Short: ниже).
            let better = p.sl_price.map_or(true, |cur| s * (new_sl - cur) > 0.0);
            if better {
                p.sl_price = Some(new_sl);
                p.sl_moved = true;
            }
        }
    }

    /// Обрабатывает сигнал на закрытии свечи `index`: ставит вход на следующую свечу или разворачивает позицию.
    fn on_signal(&mut self, side: Side, index: usize, c: &Kline, pending: &mut Option<Side>) {
        let current = self.position.as_ref().map(|p| p.side);
        match current {
            // Сигнал в ту же сторону, пока позиция открыта: игнорируем (пирамидинга нет).
            Some(cur) if cur == side => {}
            // Сигнал против позиции: закрываем по close и входим в обратную сторону на следующем open.
            Some(_) => {
                if self.cfg.reverse_on_opposite {
                    self.close(c.close, index, c.close_time_ms, ExitReason::Reverse, false);
                    *pending = Some(side);
                }
            }
            // Позиции нет: вход, если прошёл cooldown.
            None => {
                // Cooldown пройден, если с последнего выхода прошло не меньше cooldown_candles свечей.
                let cooled = self.last_exit_index.map_or(true, |l| {
                    index.saturating_sub(l) >= self.cfg.cooldown_candles
                });
                if cooled {
                    *pending = Some(side);
                }
            }
        }
    }

    /// Эквити по рынку = реализованный баланс + нереализованный PnL по цене `price`.
    fn mark_to_market(&self, price: f64) -> f64 {
        match &self.position {
            // Нереализованный PnL = (цена - вход) * qty * знак стороны.
            Some(p) => self.balance + (price - p.entry_price) * p.qty * p.side.sign(),
            None => self.balance,
        }
    }
}

/// Запускает симуляцию: свечи + сигналы + конфиг -> отчёт.
pub fn run_backtest(candles: &[Kline], signals: &[Signal], cfg: &BacktestConfig) -> BacktestReport {
    // Сигналы раскладываются по свечам: signal_at[i] = сторона сигнала на свече i (более поздний перезаписывает ранний).
    let mut signal_at: Vec<Option<Side>> = vec![None; candles.len()];
    for sig in signals {
        if sig.candle_index < candles.len() {
            signal_at[sig.candle_index] = Some(sig.side);
        }
    }

    let mut engine = Engine::new(cfg);
    let mut equity_curve = Vec::with_capacity(candles.len());
    // Отложенный вход: сигнал со свечи i-1 исполняется на open свечи i.
    let mut pending: Option<Side> = None;

    for (i, c) in candles.iter().enumerate() {
        // 1. Исполняем отложенный вход по open текущей свечи.
        if let Some(side) = pending.take() {
            if engine.position.is_none() {
                engine.open(side, i, c);
            }
        }
        // 2. Проверяем выходы внутри этой свечи (включая свечу входа).
        engine.check_exit(i, c);
        // 3. Обрабатываем сигнал, пришедший на закрытии этой свечи.
        if let Some(side) = signal_at[i] {
            engine.on_signal(side, i, c, &mut pending);
        }
        // 4. Фиксируем эквити на закрытии свечи.
        equity_curve.push(engine.mark_to_market(c.close));
    }

    // Принудительное закрытие в конце данных, чтобы нереализованный PnL попал в статистику.
    if let Some(last) = candles.last() {
        let last_index = candles.len() - 1;
        if engine.position.is_some() {
            engine.close(
                last.close,
                last_index,
                last.close_time_ms,
                ExitReason::EndOfData,
                false,
            );
            if let Some(v) = equity_curve.last_mut() {
                *v = engine.balance;
            }
        }
    }

    let stats = summarize(
        &engine.trades,
        &equity_curve,
        cfg.initial_balance,
        engine.balance,
    );
    BacktestReport {
        trades: engine.trades,
        equity_curve,
        stats,
    }
}

/// Считает итоговую статистику по сделкам и кривой эквити.
fn summarize(trades: &[Trade], curve: &[f64], initial: f64, final_balance: f64) -> Stats {
    let mut st = Stats {
        total_trades: trades.len(),
        final_balance,
        ..Default::default()
    };
    // Суммы прибылей и убытков отдельно: нужны для profit factor.
    let mut profit_sum = 0.0;
    let mut loss_sum = 0.0;

    for t in trades {
        st.gross_pnl += t.gross_pnl;
        st.total_fees += t.fees;
        st.net_pnl += t.net_pnl;
        if t.net_pnl > 0.0 {
            st.wins += 1;
            profit_sum += t.net_pnl;
        } else {
            st.losses += 1;
            loss_sum += t.net_pnl.abs();
        }
        match t.side {
            Side::Long => st.longs += 1,
            Side::Short => st.shorts += 1,
        }
        match t.exit_reason {
            ExitReason::TakeProfit => st.exits_tp += 1,
            ExitReason::StopLoss => st.exits_sl += 1,
            ExitReason::Timeout => st.exits_timeout += 1,
            ExitReason::Reverse => st.exits_reverse += 1,
            ExitReason::EndOfData => st.exits_end += 1,
            ExitReason::TrailingStop => st.exits_trailing += 1,
        }
    }

    if st.total_trades > 0 {
        // Win rate = выигрышные / все * 100.
        st.win_rate_pct = st.wins as f64 / st.total_trades as f64 * 100.0;
        // Средний PnL на сделку = суммарный чистый PnL / число сделок.
        st.avg_net_pnl = st.net_pnl / st.total_trades as f64;
    }
    // Profit factor = прибыли / убытки (inf, если убытков нет).
    st.profit_factor = if loss_sum > 0.0 {
        profit_sum / loss_sum
    } else {
        f64::INFINITY
    };
    // Доходность = (финальный баланс - стартовый) / стартовый * 100.
    st.return_pct = (final_balance - initial) / initial * 100.0;

    // Макс. просадка: идём по кривой, держим исторический пик, dd = (пик - текущее) / пик * 100.
    let mut peak = initial;
    let mut max_dd = 0.0_f64;
    for &eq in curve {
        peak = peak.max(eq);
        if peak > 0.0 {
            max_dd = max_dd.max((peak - eq) / peak * 100.0);
        }
    }
    st.max_drawdown_pct = max_dd;
    st
}

/// Печатает короткий отчёт в консоль.
pub fn print_report(r: &BacktestReport) {
    let s = &r.stats;
    println!("===== BACKTEST =====");
    println!(
        "Сделок: {} (long {}, short {})",
        s.total_trades, s.longs, s.shorts
    );
    println!(
        "Плюс: {}, минус: {}, win rate: {:.2}%",
        s.wins, s.losses, s.win_rate_pct
    );
    println!(
        "Gross PnL: {:.2}, комиссии: {:.2}, Net PnL: {:.2}",
        s.gross_pnl, s.total_fees, s.net_pnl
    );
    println!("Баланс: {:.2} ({:+.2}%)", s.final_balance, s.return_pct);
    println!(
        "Profit factor: {:.2}, средний PnL: {:.2}",
        s.profit_factor, s.avg_net_pnl
    );
    println!("Макс. просадка: {:.2}%", s.max_drawdown_pct);
    println!(
        "Выходы: TP {}, SL {}, trailing/BE {}, timeout {}, reverse {}, end {}",
        s.exits_tp, s.exits_sl, s.exits_trailing, s.exits_timeout, s.exits_reverse, s.exits_end
    );
}

/// Диагностика «почти дошли до TP»: среди сделок, закрытых не по тейку,
/// считает долю тех, у кого MFE достиг заданной доли пути до тейка.
pub fn print_near_miss(r: &BacktestReport, cfg: &BacktestConfig) {
    let Some(tp_pct) = cfg.take_profit_pct else {
        return;
    };
    // Сделки, закрытые не по тейку.
    let missed: Vec<&Trade> = r
        .trades
        .iter()
        .filter(|t| t.exit_reason != ExitReason::TakeProfit)
        .collect();
    let total = missed.len().max(1) as f64;
    println!(
        "===== NEAR-MISS (сделок не по TP: {}, TP = {:.3}%) =====",
        missed.len(),
        tp_pct
    );
    for frac in [0.5, 0.7, 0.8, 0.9] {
        // Порог MFE в % = доля * TP%.
        let thr = tp_pct * frac;
        let cnt = missed.iter().filter(|t| t.mfe_pct >= thr).count();
        println!(
            "MFE >= {:>3.0}% пути до TP ({:.3}%): {} ({:.1}%)",
            frac * 100.0,
            thr,
            cnt,
            cnt as f64 / total * 100.0
        );
    }
    // Средний MFE и MAE по сделкам, закрытым по стопу: показывает, насколько «шумом» их выбивает.
    let stops: Vec<&&Trade> = missed
        .iter()
        .filter(|t| t.exit_reason == ExitReason::StopLoss)
        .collect();
    if !stops.is_empty() {
        let n = stops.len() as f64;
        println!(
            "SL-сделки: средний MFE {:.3}%, средний MAE {:.3}%",
            stops.iter().map(|t| t.mfe_pct).sum::<f64>() / n,
            stops.iter().map(|t| t.mae_pct).sum::<f64>() / n
        );
    }
}

/// Edge сигнала без TP/SL: средняя доходность через h свечей после входа, отдельно для all/long/short.
/// Вход по open свечи i+1 (как в движке), выход по close свечи i+h; h = 1 означает выход на закрытии свечи входа.
pub fn print_forward_returns(
    candles: &[Kline],
    signals: &[Signal],
    cfg: &BacktestConfig,
    horizons: &[usize],
) {
    // Круговые издержки в %: 2 * (taker + slippage) в bps, переведённые в % (1 bps = 0.01%).
    let cost_pct = 2.0 * (cfg.taker_fee_bps + cfg.slippage_bps) / 100.0;
    println!(
        "===== FORWARD RETURNS (издержки круга {:.3}%) =====",
        cost_pct
    );

    for &h in horizons {
        for (name, filter) in [
            ("all", None),
            ("long", Some(Side::Long)),
            ("short", Some(Side::Short)),
        ] {
            // Доходности в % с учётом стороны: s * (close_exit - open_entry) / open_entry * 100.
            let mut rets: Vec<f64> = Vec::new();
            for sig in signals {
                if filter.map_or(false, |f| f != sig.side) {
                    continue;
                }
                let entry_idx = sig.candle_index + 1;
                let exit_idx = sig.candle_index + h;
                if exit_idx >= candles.len() || entry_idx >= candles.len() {
                    continue;
                }
                let entry = candles[entry_idx].open;
                let exit = candles[exit_idx].close;
                rets.push(sig.side.sign() * (exit - entry) / entry * 100.0);
            }
            let n = rets.len();
            if n < 2 {
                continue;
            }
            // Среднее = сумма / n.
            let mean = rets.iter().sum::<f64>() / n as f64;
            // Выборочная дисперсия = сумма (r - mean)^2 / (n - 1).
            let var = rets.iter().map(|r| (r - mean).powi(2)).sum::<f64>() / (n as f64 - 1.0);
            // t-статистика среднего = mean / (std / sqrt(n)); |t| > 2 примерно значимо на 5%.
            let t = mean / (var.sqrt() / (n as f64).sqrt());
            // Доля положительных исходов в %.
            let win = rets.iter().filter(|r| **r > 0.0).count() as f64 / n as f64 * 100.0;
            println!(
                "h={:>4} {:<5} n={:>5} mean={:+.4}% t={:+.2} win={:>5.1}% mean-издержки={:+.4}%",
                h,
                name,
                n,
                mean,
                t,
                win,
                mean - cost_pct
            );
        }
    }
}

/// Контроль для forward returns: доходность БЕЗ сигнала, long на каждой h-й свече.
/// Окна не пересекаются (шаг = h), поэтому t-статистика честная. Short = знак минус от long.
pub fn print_baseline_returns(candles: &[Kline], horizons: &[usize]) {
    println!("===== BASELINE (без сигнала; short = -long) =====");
    for &h in horizons {
        // Доходности long в %: (close свечи i+h - open свечи i+1) / open свечи i+1 * 100.
        let mut rets: Vec<f64> = Vec::new();
        let mut i = 0usize;
        while i + h < candles.len() {
            let entry = candles[i + 1].open;
            let exit = candles[i + h].close;
            rets.push((exit - entry) / entry * 100.0);
            // Шаг = h свечей: следующее окно начинается там, где закончилось предыдущее.
            i += h.max(1);
        }
        let n = rets.len();
        if n < 2 {
            continue;
        }
        // Среднее = сумма / n.
        let mean = rets.iter().sum::<f64>() / n as f64;
        // Выборочная дисперсия = сумма (r - mean)^2 / (n - 1).
        let var = rets.iter().map(|r| (r - mean).powi(2)).sum::<f64>() / (n as f64 - 1.0);
        // t-статистика среднего = mean / (std / sqrt(n)).
        let t = mean / (var.sqrt() / (n as f64).sqrt());
        println!(
            "h={:>4} n={:>6} long mean={:+.4}% t={:+.2} | short mean={:+.4}%",
            h, n, mean, t, -mean
        );
    }
}

/// Насколько сигналы совпадают с локальными экстремумами цены и насколько опаздывают.
/// `search` - полуширина окна поиска экстремума (в свечах), `tolerance` - допуск «попадания» (в свечах).
/// ВНИМАНИЕ: окно [i-search, i+search] включает будущее относительно сигнала, это оценка задним числом.
pub fn print_extremum_lag(candles: &[Kline], signals: &[Signal], search: usize, tolerance: usize) {
    // Индекс экстремума в окне вокруг свечи i: Long ищет минимум low, Short ищет максимум high.
    // None, если окно выходит за границы данных.
    let extremum_idx = |i: usize, side: Side| -> Option<usize> {
        if i < search || i + search + 1 >= candles.len() {
            return None;
        }
        let range = (i - search)..=(i + search);
        match side {
            Side::Long => range.min_by(|&a, &b| candles[a].low.total_cmp(&candles[b].low)),
            Side::Short => range.max_by(|&a, &b| candles[a].high.total_cmp(&candles[b].high)),
        }
    };

    // Медиана: сортируем копию и берём средний элемент.
    let median = |v: &mut Vec<f64>| -> f64 {
        v.sort_by(|a, b| a.total_cmp(b));
        v[v.len() / 2]
    };

    println!("===== EXTREMUM LAG (окно ±{search}, допуск ±{tolerance} свечей) =====");
    for (name, side) in [
        ("long (локальный минимум)", Side::Long),
        ("short (локальный максимум)", Side::Short),
    ] {
        // Смещение i - m (свечей): > 0 значит, экстремум был ДО сигнала.
        let mut offsets: Vec<f64> = Vec::new();
        // Сколько процентов цена успела отойти от экстремума до цены входа (open следующей свечи).
        let mut moved: Vec<f64> = Vec::new();
        let mut hits = 0usize;

        for sig in signals.iter().filter(|s| s.side == side) {
            let i = sig.candle_index;
            let Some(m) = extremum_idx(i, side) else {
                continue;
            };
            let Some(entry) = candles.get(i + 1).map(|c| c.open) else {
                continue;
            };

            let off = i as i64 - m as i64;
            offsets.push(off as f64);
            if off.unsigned_abs() as usize <= tolerance {
                hits += 1;
            }
            // Long: (вход - low экстремума) / low * 100; Short: (high экстремума - вход) / high * 100.
            let pct = match side {
                Side::Long => (entry - candles[m].low) / candles[m].low * 100.0,
                Side::Short => (candles[m].high - entry) / candles[m].high * 100.0,
            };
            moved.push(pct);
        }
        if offsets.is_empty() {
            continue;
        }

        // Baseline: та же доля попаданий для КАЖДОЙ свечи ряда (случайная точка).
        let (mut b_hits, mut b_total) = (0usize, 0usize);
        for i in search..candles.len().saturating_sub(search + 1) {
            if let Some(m) = extremum_idx(i, side) {
                b_total += 1;
                if (i as i64 - m as i64).unsigned_abs() as usize <= tolerance {
                    b_hits += 1;
                }
            }
        }

        let n = offsets.len();
        // Доля сигналов, у которых экстремум оказался ПОСЛЕ сигнала (цена ещё продолжила идти против нас).
        let after = offsets.iter().filter(|o| **o < 0.0).count() as f64 / n as f64 * 100.0;
        println!(
            "{name}: n={n}, hit rate {:.1}% (baseline {:.1}%), экстремум после сигнала: {:.1}%",
            hits as f64 / n as f64 * 100.0,
            b_hits as f64 / b_total.max(1) as f64 * 100.0,
            after
        );
        println!(
            "  медианное смещение: {:+.0} свечей (>0 = экстремум был раньше сигнала), уже прошло от экстремума до входа: {:.3}%",
            median(&mut offsets),
            median(&mut moved)
        );
    }
}

/// Forward returns для входа ЛИМИТКОЙ вместо рыночного входа.
/// Лимитная цена: от close свечи сигнала на `offset%` в сторону лучшей цены (Long ниже, Short выше).
/// Ордер живёт `ttl` свечей; исполнение только при пробое уровня (Long: low < limit, Short: high > limit).
/// Выход через `h` свечей после свечи исполнения по её close. Издержки = maker на входе + taker и проскальзывание на выходе.
pub fn print_limit_entry_returns(
    candles: &[Kline],
    signals: &[Signal],
    cfg: &BacktestConfig,
    offsets_pct: &[f64],
    ttl: usize,
    horizons: &[usize],
) {
    // Издержки круга в %: (maker + taker + slippage) в bps / 100 (1 bps = 0.01%).
    let cost_pct = (cfg.maker_fee_bps + cfg.taker_fee_bps + cfg.slippage_bps) / 100.0;
    println!("===== LIMIT ENTRY (ttl {ttl} свечей, издержки круга {cost_pct:.3}%) =====");

    for &off in offsets_pct {
        for &h in horizons {
            // Доходности исполненных сделок в %, число рассмотренных сигналов.
            let mut rets: Vec<f64> = Vec::new();
            let mut total = 0usize;

            for sig in signals {
                let i = sig.candle_index;
                // Нужен запас данных на ожидание ордера и на горизонт выхода.
                if i + ttl + h >= candles.len() {
                    continue;
                }
                total += 1;
                let s = sig.side.sign();
                // Лимитная цена = close * (1 - s * offset / 100): Long ниже, Short выше.
                let limit = candles[i].close * (1.0 - s * off / 100.0);

                // Первая свеча в окне ожидания, которая пробила уровень.
                let fill = (i + 1..=i + ttl).find_map(|j| {
                    let c = &candles[j];
                    match sig.side {
                        // Gap: если свеча открылась уже за уровнем, исполняемся по open (лучше лимитки).
                        Side::Long if c.low < limit => Some((j, limit.min(c.open))),
                        Side::Short if c.high > limit => Some((j, limit.max(c.open))),
                        _ => None,
                    }
                });
                let Some((j, fill_price)) = fill else {
                    continue;
                };

                // Доходность = s * (close свечи j+h - цена исполнения) / цена исполнения * 100.
                let exit = candles[j + h].close;
                rets.push(s * (exit - fill_price) / fill_price * 100.0);
            }

            let n = rets.len();
            if n < 2 {
                println!("offset={off:.2}% h={h:>3}: исполнено {n} из {total}");
                continue;
            }
            // Среднее = сумма / n.
            let mean = rets.iter().sum::<f64>() / n as f64;
            // Выборочная дисперсия = сумма (r - mean)^2 / (n - 1).
            let var = rets.iter().map(|r| (r - mean).powi(2)).sum::<f64>() / (n as f64 - 1.0);
            // t-статистика среднего = mean / (std / sqrt(n)).
            let t = mean / (var.sqrt() / (n as f64).sqrt());
            // Доля положительных исходов и доля исполненных ордеров, в %.
            let win = rets.iter().filter(|r| **r > 0.0).count() as f64 / n as f64 * 100.0;
            let fill_rate = n as f64 / total as f64 * 100.0;
            println!(
                "offset={off:.2}% h={h:>3} n={n:>5} fill={fill_rate:>5.1}% mean={mean:+.4}% t={t:+.2} win={win:>5.1}% mean-издержки={:+.4}%",
                mean - cost_pct
            );
        }
    }
}

/// Простейшая стратегия «в рынке всегда»: вход по open свечи после сигнала,
/// разворот по open свечи после противоположного сигнала. Без TP/SL, без параметров.
/// Повторный сигнал в ту же сторону игнорируется.
pub fn print_swing_flip(candles: &[Kline], signals: &[Signal], cfg: &BacktestConfig) {
    // Издержки круга в %: вход и выход рыночные, каждый с комиссией taker и проскальзыванием.
    // 2 * (taker + slippage) в bps / 100 (1 bps = 0.01%).
    let cost_pct = 2.0 * (cfg.taker_fee_bps + cfg.slippage_bps) / 100.0;

    // Сигналы по возрастанию индекса свечи.
    let mut sorted: Vec<&Signal> = signals.iter().collect();
    sorted.sort_by_key(|s| s.candle_index);

    // Закрытые отрезки: (сторона, доходность в %, длина в свечах).
    let mut swings: Vec<(Side, f64, usize)> = Vec::new();
    // Текущая позиция: (сторона, свеча входа, цена входа).
    let mut open: Option<(Side, usize, f64)> = None;

    for sig in sorted {
        // Исполнение по open следующей свечи после сигнала.
        let exec = sig.candle_index + 1;
        if exec >= candles.len() {
            break;
        }
        let price = candles[exec].open;
        match open {
            // Сигнал в ту же сторону: позиция уже открыта, ничего не делаем.
            Some((side, _, _)) if side == sig.side => {}
            // Противоположный сигнал: закрываем отрезок и разворачиваемся по той же цене.
            Some((side, entry_i, entry_p)) => {
                // Доходность = s * (выход - вход) / вход * 100.
                let r = side.sign() * (price - entry_p) / entry_p * 100.0;
                swings.push((side, r, exec - entry_i));
                open = Some((sig.side, exec, price));
            }
            // Позиции нет: открываем первую.
            None => open = Some((sig.side, exec, price)),
        }
    }

    let n = swings.len();
    if n < 2 {
        println!("swing flip: мало отрезков ({n})");
        return;
    }
    let mut rets: Vec<f64> = swings.iter().map(|s| s.1).collect();
    // Среднее = сумма / n.
    let mean = rets.iter().sum::<f64>() / n as f64;
    // Выборочная дисперсия = сумма (r - mean)^2 / (n - 1).
    let var = rets.iter().map(|r| (r - mean).powi(2)).sum::<f64>() / (n as f64 - 1.0);
    // t-статистика среднего = mean / (std / sqrt(n)).
    let t = mean / (var.sqrt() / (n as f64).sqrt());
    // Средний размер хода по модулю: показывает, какие движения вообще ловятся.
    let mean_abs = rets.iter().map(|r| r.abs()).sum::<f64>() / n as f64;
    // Доля прибыльных отрезков и средняя длина в свечах.
    let win = rets.iter().filter(|r| **r > 0.0).count() as f64 / n as f64 * 100.0;
    let mean_len = swings.iter().map(|s| s.2).sum::<usize>() as f64 / n as f64;
    // Медиана: средний элемент отсортированной копии.
    rets.sort_by(|a, b| a.total_cmp(b));
    let median = rets[n / 2];

    println!(
        "swing flip: n={n} (long {}, short {}), средняя длина {mean_len:.0} свечей",
        swings.iter().filter(|s| s.0 == Side::Long).count(),
        swings.iter().filter(|s| s.0 == Side::Short).count()
    );
    println!(
        "  mean={mean:+.4}% median={median:+.4}% t={t:+.2} win={win:.1}% | средний |ход|={mean_abs:.3}% | издержки {cost_pct:.3}% | mean-издержки={:+.4}%",
        mean - cost_pct
    );
}

/// Экскурсии после входа: на сколько цена за `horizon` свечей уходит в нашу сторону (MFE)
/// и против (MAE). Сравнение с базой (каждая свеча как точка входа) показывает перекос сигнала.
pub fn print_excursions(candles: &[Kline], signals: &[Signal], horizon: usize) {
    // (MFE%, MAE%) для входа по open свечи i+1 и окна из `horizon` свечей; оба значения >= 0.
    let excursion = |i: usize, side: Side| -> Option<(f64, f64)> {
        let end = i + horizon;
        if end >= candles.len() {
            return None;
        }
        let entry = candles[i + 1].open;
        let w = &candles[i + 1..=end];
        // Long: лучшая цена = max high, худшая = min low. Short: наоборот.
        let (best, worst) = match side {
            Side::Long => (
                w.iter().map(|c| c.high).fold(f64::MIN, f64::max),
                w.iter().map(|c| c.low).fold(f64::MAX, f64::min),
            ),
            Side::Short => (
                w.iter().map(|c| c.low).fold(f64::MAX, f64::min),
                w.iter().map(|c| c.high).fold(f64::MIN, f64::max),
            ),
        };
        let s = side.sign();
        // MFE% = s*(best - entry)/entry*100; MAE% = |s*(worst - entry)/entry*100|.
        Some((
            s * (best - entry) / entry * 100.0,
            (s * (worst - entry) / entry * 100.0).abs(),
        ))
    };

    // Печатает сводку по набору пар (MFE, MAE).
    let summary = |label: &str, v: &mut Vec<(f64, f64)>| {
        let n = v.len();
        if n == 0 {
            return;
        }
        // Средние = сумма / n; доля случаев, где ход в нашу сторону больше хода против.
        let mfe = v.iter().map(|p| p.0).sum::<f64>() / n as f64;
        let mae = v.iter().map(|p| p.1).sum::<f64>() / n as f64;
        let better = v.iter().filter(|p| p.0 > p.1).count() as f64 / n as f64 * 100.0;
        // Медианы MFE и MAE: сортируем каждую колонку отдельно.
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
        let med_mfe = v[n / 2].0;
        v.sort_by(|a, b| a.1.total_cmp(&b.1));
        let med_mae = v[n / 2].1;
        println!(
            "  {label:<8} n={n:>6} MFE mean={mfe:.3}% med={med_mfe:.3}% | MAE mean={mae:.3}% med={med_mae:.3}% | MFE>MAE: {better:.1}%"
        );
    };

    println!("===== EXCURSIONS (горизонт {horizon} свечей) =====");
    for (name, side) in [("long", Side::Long), ("short", Side::Short)] {
        println!("{name}:");
        let mut sig_v: Vec<(f64, f64)> = signals
            .iter()
            .filter(|s| s.side == side)
            .filter_map(|s| excursion(s.candle_index, side))
            .collect();
        summary("сигналы", &mut sig_v);
        // База: каждая свеча ряда как точка входа в ту же сторону.
        let mut base_v: Vec<(f64, f64)> = (0..candles.len())
            .filter_map(|i| excursion(i, side))
            .collect();
        summary("база", &mut base_v);
    }
}

/// Закрытый отрезок «от сигнала до противоположного сигнала».
#[derive(Clone, Copy, Debug)]
pub struct Swing {
    pub side: Side,
    /// Доходность в % без издержек: s * (выход - вход) / вход * 100.
    pub ret_pct: f64,
    pub entry_i: usize,
    pub exit_i: usize,
}

/// Строит отрезки из сигналов, отсортированных по индексу свечи.
/// Вход и разворот по open свечи после сигнала; сигнал в ту же сторону игнорируется.
fn build_swings(candles: &[Kline], sorted: &[Signal]) -> Vec<Swing> {
    let mut out = Vec::new();
    // Текущая позиция: (сторона, свеча входа, цена входа).
    let mut open: Option<(Side, usize, f64)> = None;
    for sig in sorted {
        let exec = sig.candle_index + 1;
        if exec >= candles.len() {
            break;
        }
        let price = candles[exec].open;
        match open {
            Some((side, _, _)) if side == sig.side => {}
            Some((side, entry_i, entry_p)) => {
                // Доходность = s * (выход - вход) / вход * 100.
                let r = side.sign() * (price - entry_p) / entry_p * 100.0;
                out.push(Swing {
                    side,
                    ret_pct: r,
                    entry_i,
                    exit_i: exec,
                });
                open = Some((sig.side, exec, price));
            }
            None => open = Some((sig.side, exec, price)),
        }
    }
    out
}

/// Простой генератор псевдослучайных чисел xorshift64 (без внешних крейтов).
struct XorShift(u64);

impl XorShift {
    /// Следующее число: три сдвига с XOR (классический xorshift64).
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    /// Число в диапазоне 0..n (остаток от деления; смещение при малых n пренебрежимо).
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// Проверка swing flip: (1) тест перестановки сторон, (2) стабильность по периодам.
/// `from` - начало оцениваемого периода (для разбиения на `chunks` равных частей),
/// `n_perm` - число перестановок.
pub fn print_swing_validation(
    candles: &[Kline],
    signals: &[Signal],
    cfg: &BacktestConfig,
    n_perm: usize,
    chunks: usize,
    from: usize,
) {
    // Издержки отрезка в %: вход и выход рыночные, 2 * (taker + slippage) в bps / 100.
    let cost_pct = 2.0 * (cfg.taker_fee_bps + cfg.slippage_bps) / 100.0;
    let mut sorted: Vec<Signal> = signals.to_vec();
    sorted.sort_by_key(|s| s.candle_index);

    let swings = build_swings(candles, &sorted);
    if swings.len() < 10 {
        println!("  мало отрезков ({}), проверка пропущена", swings.len());
        return;
    }
    // Среднее по набору доходностей = сумма / n.
    let mean_of = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
    let rets: Vec<f64> = swings.iter().map(|s| s.ret_pct).collect();
    let real = mean_of(&rets);

    // (1) Перестановка: времена сигналов те же, стороны перемешаны (алгоритм Фишера-Йетса).
    let mut rng = XorShift(0x9E37_79B9_7F4A_7C15);
    let mut sides: Vec<Side> = sorted.iter().map(|s| s.side).collect();
    let mut perm_means: Vec<f64> = Vec::with_capacity(n_perm);
    for _ in 0..n_perm {
        for i in (1..sides.len()).rev() {
            let j = rng.below(i + 1);
            sides.swap(i, j);
        }
        let shuffled: Vec<Signal> = sorted
            .iter()
            .zip(&sides)
            .map(|(s, &side)| Signal {
                candle_index: s.candle_index,
                side,
            })
            .collect();
        let sw = build_swings(candles, &shuffled);
        if !sw.is_empty() {
            let r: Vec<f64> = sw.iter().map(|s| s.ret_pct).collect();
            perm_means.push(mean_of(&r));
        }
    }
    // Среднее и стандартное отклонение средних случайных прогонов.
    let pm = mean_of(&perm_means);
    let psd = (perm_means.iter().map(|m| (m - pm).powi(2)).sum::<f64>()
        / (perm_means.len() as f64 - 1.0))
        .sqrt();
    // p-value (односторонний) = (число случайных прогонов не хуже реального + 1) / (прогонов + 1).
    let ge = perm_means.iter().filter(|m| **m >= real).count();
    let p = (ge as f64 + 1.0) / (perm_means.len() as f64 + 1.0);

    println!(
        "  n={} mean={:+.4}% (после издержек {:+.4}%) | случайные стороны: {:+.4}% ± {:.4}% | p={:.4}",
        swings.len(),
        real,
        real - cost_pct,
        pm,
        psd,
        p
    );

    // (2) Стабильность: отрезки по периоду выхода, период [from, len) делится на `chunks` частей.
    let span = candles.len() - from;
    let mut line = String::from("  по периодам:");
    for k in 0..chunks {
        let lo = from + span * k / chunks;
        let hi = from + span * (k + 1) / chunks;
        let part: Vec<f64> = swings
            .iter()
            .filter(|s| s.exit_i >= lo && s.exit_i < hi)
            .map(|s| s.ret_pct)
            .collect();
        if part.is_empty() {
            line.push_str(&format!(" [{k}] n=0"));
        } else {
            line.push_str(&format!(
                " [{k}] n={} mean={:+.3}%",
                part.len(),
                mean_of(&part)
            ));
        }
    }
    println!("{line}");
}

/// Анализ по децилям: связан ли признак с доходностью вперёд.
/// Точки берутся с шагом h свечей, поэтому окна доходности не пересекаются и t-статистика честная.
/// Вход по open свечи i+1, выход по close свечи i+h. `bins` - число корзин (10 = децили).
pub fn print_decile_analysis<F>(
    candles: &[Kline],
    rows: &[FeatureRow],
    name: &str,
    feature: F,
    h: usize,
    bins: usize,
) where
    F: Fn(&FeatureRow) -> Option<f64>,
{
    // Точки (значение признака, доходность вперёд в %).
    let mut pts: Vec<(f64, f64)> = Vec::new();
    let mut k = 0usize;
    while k < rows.len() {
        let i = rows[k].index;
        if i + h < candles.len() {
            if let Some(x) = feature(&rows[k]) {
                let entry = candles[i + 1].open;
                let exit = candles[i + h].close;
                // Доходность long = (выход - вход) / вход * 100.
                pts.push((x, (exit - entry) / entry * 100.0));
            }
        }
        k += h.max(1);
    }
    if pts.len() < bins * 30 {
        println!("{name} h={h}: мало точек ({})", pts.len());
        return;
    }
    // Сортируем по значению признака и режем на корзины одинакового размера.
    pts.sort_by(|a, b| a.0.total_cmp(&b.0));
    let per = pts.len() / bins;

    // Среднее, дисперсия, n по корзине: сумма / n, сумма (r - mean)^2 / (n - 1).
    let stats = |slice: &[(f64, f64)]| -> (f64, f64, usize) {
        let n = slice.len();
        let mean = slice.iter().map(|p| p.1).sum::<f64>() / n as f64;
        let var = slice.iter().map(|p| (p.1 - mean).powi(2)).sum::<f64>() / (n as f64 - 1.0);
        (mean, var, n)
    };

    println!("===== DECILES {name}, h={h}, n={} =====", pts.len());
    let mut first = (0.0, 0.0, 0usize);
    let mut last = (0.0, 0.0, 0usize);
    for b in 0..bins {
        let lo = b * per;
        // Последняя корзина забирает остаток.
        let hi = if b + 1 == bins {
            pts.len()
        } else {
            (b + 1) * per
        };
        let (mean, var, n) = stats(&pts[lo..hi]);
        // t-статистика среднего корзины = mean / sqrt(var / n).
        let t = mean / (var / n as f64).sqrt();
        println!(
            "  [{b}] признак {:>10.4}..{:>10.4}  n={n:>6} mean={mean:+.4}% t={t:+.2}",
            pts[lo].0,
            pts[hi - 1].0
        );
        if b == 0 {
            first = (mean, var, n);
        }
        if b + 1 == bins {
            last = (mean, var, n);
        }
    }
    // Спред верхняя - нижняя корзина; t = разность / sqrt(var1/n1 + var2/n2).
    let spread = last.0 - first.0;
    let se = (first.1 / first.2 as f64 + last.1 / last.2 as f64).sqrt();
    println!("  спред top-bottom = {spread:+.4}% (t={:+.2})", spread / se);
}

/// Хвостовой анализ признака: доходность long через h свечей по корзинам с произвольными границами квантилей.
/// Берётся каждая свеча (шаг 1), окна перекрываются, поэтому эффективное n = n / h, а t считается по нему.
/// Для корзин нижней половины считается long, для верхней short; net = среднее стороны - издержки круга.
/// `edges` - возрастающие границы квантилей от 0.0 до 1.0 (например, 0.0, 0.001, 0.01, ... 1.0).
pub fn print_tail_analysis<F>(
    candles: &[Kline],
    rows: &[FeatureRow],
    name: &str,
    feature: F,
    h: usize,
    edges: &[f64],
    cost_pct: f64,
) where
    F: Fn(&FeatureRow) -> Option<f64>,
{
    // Точки (значение признака, доходность long в %) для каждой свечи с достаточным запасом данных.
    let mut pts: Vec<(f64, f64)> = Vec::new();
    for row in rows {
        let i = row.index;
        if i + h >= candles.len() {
            continue;
        }
        if let Some(x) = feature(row) {
            if x.is_finite() {
                let entry = candles[i + 1].open;
                let exit = candles[i + h].close;
                // Доходность long = (выход - вход) / вход * 100.
                pts.push((x, (exit - entry) / entry * 100.0));
            }
        }
    }
    let n_all = pts.len();
    if n_all < 1000 {
        println!("{name} h={h}: мало точек ({n_all})");
        return;
    }
    // Сортируем по значению признака: корзина = срез между границами квантилей.
    pts.sort_by(|a, b| a.0.total_cmp(&b.0));
    // Число дней в данных = свечей / 1440 (минут в сутках), нужно для частоты событий.
    let days = candles.len() as f64 / 1440.0;

    println!("===== TAIL {name}, h={h}, издержки круга {cost_pct:.3}% =====");
    for w in edges.windows(2) {
        // Границы корзины в индексах: позиция = квантиль * n.
        let lo = (w[0] * n_all as f64) as usize;
        let hi = ((w[1] * n_all as f64) as usize).min(n_all);
        if hi <= lo + 1 {
            continue;
        }
        let slice = &pts[lo..hi];
        let n = slice.len();
        // Среднее = сумма / n; выборочная дисперсия = сумма (r - mean)^2 / (n - 1).
        let mean = slice.iter().map(|p| p.1).sum::<f64>() / n as f64;
        let var = slice.iter().map(|p| (p.1 - mean).powi(2)).sum::<f64>() / (n as f64 - 1.0);
        // Эффективное n из-за перекрытия окон: n / h; t = mean / sqrt(var / n_eff).
        let n_eff = (n as f64 / h as f64).max(1.0);
        let t = mean / (var / n_eff).sqrt();
        // Медиана защищает от выбросов (сбойные свечи): средний элемент отсортированных доходностей.
        let mut rets: Vec<f64> = slice.iter().map(|p| p.1).collect();
        rets.sort_by(|a, b| a.total_cmp(b));
        let median = rets[n / 2];
        // Сторона по середине корзины: нижняя половина - long, верхняя - short.
        let mid = (w[0] + w[1]) / 2.0;
        let (side, gross) = if mid < 0.5 {
            ("long ", mean)
        } else {
            ("short", -mean)
        };
        println!(
            "  q {:>5.1}%..{:>5.1}% признак {:>9.3}..{:>9.3} {side} свечей/день={:>7.1} mean={gross:+.4}% med={:+.4}% t_eff={:+.2} net={:+.4}%",
            w[0] * 100.0,
            w[1] * 100.0,
            slice[0].0,
            slice[n - 1].0,
            n as f64 / days,
            if mid < 0.5 { median } else { -median },
            if mid < 0.5 { t } else { -t },
            gross - cost_pct,
        );
    }
}

/// Проверка «отскока после обвала»: long после резкого падения, выход по таймеру `hold`.
/// Сигнал: roc_pct < roc_thr. Сделки не пересекаются (пауза после выхода = hold свечей),
/// поэтому n = число независимых эпизодов. Прогон повторяется для разных уровней проскальзывания.
pub fn print_crash_rebound(
    candles: &[Kline],
    rows: &[FeatureRow],
    roc_thr: f64,
    hold: usize,
    slippages_bps: &[f64],
) {
    use std::collections::BTreeMap;

    // Сигналы: каждая свеча с ROC ниже порога; движок игнорирует повторы, пока позиция открыта.
    let signals: Vec<Signal> = rows
        .iter()
        .filter(|r| r.roc_pct.map_or(false, |v| v < roc_thr))
        .map(|r| Signal {
            candle_index: r.index,
            side: Side::Long,
        })
        .collect();

    println!(
        "===== CRASH REBOUND: roc < {roc_thr}%, удержание {hold} свечей, сигнальных свечей {} =====",
        signals.len()
    );
    for &slip in slippages_bps {
        let cfg = BacktestConfig {
            // Большой баланс и фиксированный номинал: размер позиции не зависит от результата прошлых сделок.
            initial_balance: 1_000_000.0,
            sizing: Sizing::FixedQuote(1000.0),
            leverage: 1.0,
            take_profit_pct: None,
            stop_loss_pct: None,
            max_hold_candles: Some(hold),
            slippage_bps: slip,
            reverse_on_opposite: false,
            cooldown_candles: hold,
            ..Default::default()
        };
        let report = run_backtest(candles, &signals, &cfg);
        if slip == 1.0 {
            print_extreme_trades(&report, 5);
        }
        // Доходность каждой сделки в % от номинала с учётом комиссий и проскальзывания.
        let mut rets: Vec<f64> = report.trades.iter().map(|t| t.return_pct).collect();
        let n = rets.len();
        if n < 3 {
            println!("  slip {slip:>4.1} bps: мало сделок ({n})");
            continue;
        }
        // Среднее = сумма / n; выборочная дисперсия = сумма (r - mean)^2 / (n - 1).
        let mean = rets.iter().sum::<f64>() / n as f64;
        let var = rets.iter().map(|r| (r - mean).powi(2)).sum::<f64>() / (n as f64 - 1.0);
        // t-статистика среднего = mean / (std / sqrt(n)); окна не пересекаются, поправка не нужна.
        let t = mean / (var.sqrt() / (n as f64).sqrt());
        let win = rets.iter().filter(|r| **r > 0.0).count() as f64 / n as f64 * 100.0;
        // Медиана и худшая сделка: медиана - средний элемент отсортированного списка.
        rets.sort_by(|a, b| a.total_cmp(b));
        println!(
            "  slip {slip:>4.1} bps: сделок {n}, mean(net)={mean:+.4}% med={:+.4}% t={t:+.2} win={win:.1}% худшая={:+.2}%",
            rets[n / 2],
            rets[0]
        );

        // Разбивка по годам: год = 1970 + время / (среднее число мс в году), число сделок и среднее net.
        let mut by_year: BTreeMap<i64, (usize, f64)> = BTreeMap::new();
        for t in &report.trades {
            let year = 1970 + (t.entry_time_ms as f64 / 31_556_952_000.0).floor() as i64;
            let e = by_year.entry(year).or_insert((0, 0.0));
            e.0 += 1;
            e.1 += t.return_pct;
        }
        let line: Vec<String> = by_year
            .iter()
            .map(|(y, (c, s))| format!("{y}: n={c} mean={:+.3}%", s / *c as f64))
            .collect();
        println!("    по годам: {}", line.join(" | "));
    }
}

/// Печатает `k` худших и `k` лучших сделок: время входа (мс, Unix UTC), цены, доходность, MFE и MAE.
/// Нужна, чтобы отличить реальные каскады от сбойных свечей. Дату получите так: date -d @$((мс/1000)).
pub fn print_extreme_trades(report: &BacktestReport, k: usize) {
    // Сделки по возрастанию доходности: начало списка худшие, конец лучшие.
    let mut v: Vec<&Trade> = report.trades.iter().collect();
    v.sort_by(|a, b| a.return_pct.total_cmp(&b.return_pct));
    let worst = &v[..k.min(v.len())];
    let best = &v[v.len().saturating_sub(k)..];
    for (title, slice) in [("худшие", worst), ("лучшие", best)] {
        println!("--- {title} сделки ---");
        for t in slice {
            println!(
                "  вход_мс={} вход={:.2} выход={:.2} bars={} net={:+.2}% MFE={:+.2}% MAE={:+.2}%",
                t.entry_time_ms,
                t.entry_price,
                t.exit_price,
                t.bars_held,
                t.return_pct,
                t.mfe_pct,
                t.mae_pct
            );
        }
    }
}
