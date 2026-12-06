//! Recombining 1D `TrinomialTreeEngine` supporting European, Bermudan, American, barrier, and
//! general short-rate/state-dependent payoffs (`PR03`).

use tenorquant_core::Real;
use tenorquant_market::{Error, Result};

use crate::engines::{BarrierKnock, BarrierMonitoring, ExerciseStyle, VanillaOptionSpec};
use crate::{EngineKind, Model};

/// 1D recombining trinomial lattice pricing engine (`PR03`).
#[derive(Debug, Clone, Copy)]
pub struct TrinomialTreeEngine {
    /// Minimum number of lattice time steps (`>= 2`, default `100`).
    pub steps: usize,
}

impl Default for TrinomialTreeEngine {
    fn default() -> Self {
        Self { steps: 100 }
    }
}

impl TrinomialTreeEngine {
    /// Builds a merged sorted time grid containing `0.0`, `maturity`, `self.steps` uniform slices,
    /// and any explicit Bermudan exercise or discrete-barrier observation dates.
    pub fn build_time_grid(&self, maturity: f64, extra_times: &[f64]) -> Result<Vec<f64>> {
        if !maturity.is_finite() || maturity <= 0.0 || self.steps < 2 {
            return Err(Error::InvalidSpecification(
                "TrinomialTreeEngine requires maturity > 0 and steps >= 2".into(),
            ));
        }
        let mut grid = Vec::with_capacity(self.steps + 1 + extra_times.len());
        for k in 0..=self.steps {
            grid.push(maturity * (k as f64) / (self.steps as f64));
        }
        for &t in extra_times {
            if t > 0.0 && t <= maturity + 1e-12 {
                grid.push(t.min(maturity));
            }
        }
        grid.sort_by(|a, b| a.total_cmp(b));
        let mut dedup: Vec<f64> = Vec::with_capacity(grid.len());
        for t in grid {
            if dedup.last().is_none_or(|&prev| (t - prev).abs() > 1e-10) {
                dedup.push(t);
            }
        }
        Ok(dedup)
    }

    /// Prices a general state-dependent European, Bermudan, or American claim on `model` via
    /// backward induction (`PR03` / `RT08`).
    ///
    /// `exercise_payoff(t, &[x_node], model)` returns the immediate exercise value at `(t, x_node)`
    /// (for instance `(swap_npv).max(0)` for a Hull–White Bermudan swaption, or `(S - K)^+` for an
    /// American/Bermudan vanilla option).
    ///
    /// # Errors
    ///
    /// Propagates lattice construction or payoff evaluation errors.
    pub fn price_state_claim<T, F>(
        &self,
        model: &dyn Model<T>,
        exercise: &ExerciseStyle,
        exercise_payoff: F,
    ) -> Result<T>
    where
        T: Real,
        F: Fn(f64, &[T], &dyn Model<T>) -> Result<T>,
    {
        if !model.supports(EngineKind::TrinomialTree1D) {
            return Err(Error::InvalidSpecification(format!(
                "model {} does not support TrinomialTree1D",
                model.id()
            )));
        }
        let maturity = exercise.maturity();
        let extra: Vec<f64> = match exercise {
            ExerciseStyle::Bermudan { exercise_times } => exercise_times.clone(),
            _ => Vec::new(),
        };
        let times = self.build_time_grid(maturity, &extra)?;
        let slices = model.build_trinomial_tree(&times)?;
        let n_last = slices.len() - 1;

        let last_slice = &slices[n_last];
        let mut values = Vec::with_capacity(last_slice.states.len());
        for state_x in &last_slice.states {
            values.push(exercise_payoff(
                last_slice.time,
                std::slice::from_ref(state_x),
                model,
            )?);
        }

        for k in (0..n_last).rev() {
            let slice = &slices[k];
            let t_k = slice.time;
            let is_ex = match exercise {
                ExerciseStyle::European { .. } => false,
                ExerciseStyle::American { .. } => true,
                ExerciseStyle::Bermudan { exercise_times } => {
                    exercise_times.iter().any(|&et| (et - t_k).abs() <= 1e-8)
                }
            };
            let mut cur = Vec::with_capacity(slice.states.len());
            for (j, branch) in slice.branches.iter().enumerate() {
                let c = branch.center_next_index;
                let cont = branch.discount.clone()
                    * (branch.prob_down.clone() * values[c - 1].clone()
                        + branch.prob_mid.clone() * values[c].clone()
                        + branch.prob_up.clone() * values[c + 1].clone());
                if is_ex {
                    let ex_val =
                        exercise_payoff(t_k, std::slice::from_ref(&slice.states[j]), model)?;
                    cur.push(cont.max(ex_val));
                } else {
                    cur.push(cont);
                }
            }
            values = cur;
        }

        values
            .into_iter()
            .next()
            .ok_or_else(|| Error::InvalidSpecification("empty root slice on TrinomialTree".into()))
    }

    /// Prices a [`VanillaOptionSpec`] (including European/Bermudan/American exercise and Knock-Out
    /// barriers; Knock-In is handled via In–Out parity in [`crate::engines::price_vanilla_with_engine`]).
    ///
    /// # Errors
    ///
    /// Propagates lattice or barrier errors.
    pub fn price_vanilla<T: Real>(
        &self,
        model: &dyn Model<T>,
        spec: &VanillaOptionSpec<T>,
    ) -> Result<T> {
        if !model.supports(EngineKind::TrinomialTree1D) {
            return Err(Error::InvalidSpecification(format!(
                "model {} does not support TrinomialTree1D",
                model.id()
            )));
        }
        if let Some(bar) = &spec.barrier
            && bar.knock != BarrierKnock::Out
        {
            return Err(Error::InvalidSpecification(
                "TrinomialTreeEngine::price_vanilla expects Knock-Out barrier (use price_vanilla_with_engine for Knock-In parity)".into(),
            ));
        }

        let maturity = spec.exercise.maturity();
        let mut extra = Vec::new();
        if let ExerciseStyle::Bermudan { exercise_times } = &spec.exercise {
            extra.extend_from_slice(exercise_times);
        }
        if let Some(bar) = &spec.barrier
            && let BarrierMonitoring::Discrete { times } = &bar.monitoring
        {
            extra.extend_from_slice(times);
        }
        let times = self.build_time_grid(maturity, &extra)?;
        let slices = model.build_trinomial_tree(&times)?;
        let n_last = slices.len() - 1;

        let is_bar_active_at = |t: f64| -> bool {
            match &spec.barrier {
                None => false,
                Some(b) => match &b.monitoring {
                    BarrierMonitoring::Continuous => true,
                    BarrierMonitoring::Discrete { times: b_times } => {
                        b_times.iter().any(|&bt| (bt - t).abs() <= 1e-8)
                    }
                },
            }
        };

        let last_slice = &slices[n_last];
        let mut values = Vec::with_capacity(last_slice.states.len());
        let bar_end = is_bar_active_at(last_slice.time);
        for state_x in &last_slice.states {
            let spot = model.spot_at_state(last_slice.time, std::slice::from_ref(state_x))?;
            if bar_end
                && let Some(bar) = &spec.barrier
                && bar.is_breached(spot.value())
            {
                values.push(T::from_f64(bar.rebate * spec.notional));
            } else {
                values.push(spec.intrinsic(spot));
            }
        }

        for k in (0..n_last).rev() {
            let slice = &slices[k];
            let t_k = slice.time;
            let is_ex = match &spec.exercise {
                ExerciseStyle::European { .. } => false,
                ExerciseStyle::American { .. } => true,
                ExerciseStyle::Bermudan { exercise_times } => {
                    exercise_times.iter().any(|&et| (et - t_k).abs() <= 1e-8)
                }
            };
            let check_bar = is_bar_active_at(t_k);
            let mut cur = Vec::with_capacity(slice.states.len());
            for (j, branch) in slice.branches.iter().enumerate() {
                let c = branch.center_next_index;
                let cont = branch.discount.clone()
                    * (branch.prob_down.clone() * values[c - 1].clone()
                        + branch.prob_mid.clone() * values[c].clone()
                        + branch.prob_up.clone() * values[c + 1].clone());
                let spot = if is_ex || check_bar {
                    Some(model.spot_at_state(t_k, std::slice::from_ref(&slice.states[j]))?)
                } else {
                    None
                };
                if check_bar
                    && let (Some(bar), Some(s)) = (&spec.barrier, &spot)
                    && bar.is_breached(s.value())
                {
                    cur.push(T::from_f64(bar.rebate * spec.notional));
                    continue;
                }
                if is_ex && let Some(s) = spot {
                    cur.push(cont.max(spec.intrinsic(s)));
                } else {
                    cur.push(cont);
                }
            }
            values = cur;
        }

        values
            .into_iter()
            .next()
            .ok_or_else(|| Error::InvalidSpecification("empty root slice on TrinomialTree".into()))
    }
}
