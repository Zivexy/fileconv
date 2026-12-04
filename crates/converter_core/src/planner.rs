//! Conversion Planner: finds the cheapest route between two formats over the
//! graph formed by all available engine capabilities.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::engine::{ConversionEdge, EngineRegistry};
use crate::error::{ConvError, Result};
use crate::format::FormatId;
use crate::platform::PlatformAdapter;

/// Every hop costs a little extra, so shorter routes win ties.
const STEP_OVERHEAD: u32 = 10;
/// Lossy hops are avoided unless there is no reasonable alternative.
const LOSSY_PENALTY: u32 = 20;
/// Discount for the user's preferred engine.
const PREFERRED_BONUS: u32 = 5;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlannerOptions {
    /// Maximum number of hops (>= 1).
    pub max_steps: usize,
    pub allow_lossy: bool,
    pub preferred_engine: Option<String>,
    pub excluded_engines: Vec<String>,
}

impl Default for PlannerOptions {
    fn default() -> Self {
        Self {
            max_steps: 3,
            allow_lossy: true,
            preferred_engine: None,
            excluded_engines: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanStep {
    pub engine_id: String,
    pub from: FormatId,
    pub to: FormatId,
    pub cost: u32,
    pub lossy: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversionPlan {
    pub source: FormatId,
    pub target: FormatId,
    pub steps: Vec<PlanStep>,
    /// Weighted cost used for route selection.
    pub total_cost: u32,
}

impl ConversionPlan {
    pub fn is_direct(&self) -> bool {
        self.steps.len() == 1
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

pub struct ConversionPlanner {
    engines: Arc<EngineRegistry>,
    platform: Arc<dyn PlatformAdapter>,
}

fn weight(edge: &ConversionEdge, options: &PlannerOptions) -> u32 {
    let mut w = edge.cost.saturating_add(STEP_OVERHEAD);
    if edge.lossy {
        w = w.saturating_add(LOSSY_PENALTY);
    }
    if options.preferred_engine.as_deref() == Some(edge.engine_id.as_str()) {
        w = w.saturating_sub(PREFERRED_BONUS).max(1);
    }
    w
}

impl ConversionPlanner {
    pub fn new(engines: Arc<EngineRegistry>, platform: Arc<dyn PlatformAdapter>) -> Self {
        Self { engines, platform }
    }

    fn usable_edges(&self, options: &PlannerOptions) -> Vec<ConversionEdge> {
        self.engines
            .edges(self.platform.as_ref())
            .into_iter()
            .filter(|e| !options.excluded_engines.contains(&e.engine_id))
            .filter(|e| options.allow_lossy || !e.lossy)
            .collect()
    }

    pub fn plan(&self, from: &FormatId, to: &FormatId, options: &PlannerOptions) -> Result<ConversionPlan> {
        if from == to {
            return Err(ConvError::InvalidRequest(format!(
                "source and target formats are identical ('{from}')"
            )));
        }
        let edges = self.usable_edges(options);
        let max_steps = options.max_steps.max(1);

        let mut adjacency: HashMap<&FormatId, Vec<usize>> = HashMap::new();
        for (i, e) in edges.iter().enumerate() {
            adjacency.entry(&e.from).or_default().push(i);
        }

        // layers[d][format] = (best cost reaching `format` in exactly d hops, back-pointer)
        type Layer = BTreeMap<FormatId, (u32, Option<(FormatId, usize)>)>;
        let mut layers: Vec<Layer> = vec![Layer::new(); max_steps + 1];
        layers[0].insert(from.clone(), (0, None));

        for depth in 0..max_steps {
            let frontier: Vec<(FormatId, u32)> =
                layers[depth].iter().map(|(k, v)| (k.clone(), v.0)).collect();
            for (node, cost) in frontier {
                let Some(outgoing) = adjacency.get(&node) else {
                    continue;
                };
                for &ei in outgoing {
                    let edge = &edges[ei];
                    let candidate = cost.saturating_add(weight(edge, options));
                    let better = layers[depth + 1]
                        .get(&edge.to)
                        .map_or(true, |(best, _)| candidate < *best);
                    if better {
                        layers[depth + 1].insert(edge.to.clone(), (candidate, Some((node.clone(), ei))));
                    }
                }
            }
        }

        let mut best: Option<(usize, u32)> = None;
        for (d, layer) in layers.iter().enumerate().skip(1) {
            if let Some((cost, _)) = layer.get(to) {
                if best.map_or(true, |(_, c)| *cost < c) {
                    best = Some((d, *cost));
                }
            }
        }
        let (mut depth, total_cost) = best.ok_or_else(|| ConvError::NoRoute {
            from: from.to_string(),
            to: to.to_string(),
        })?;

        let mut steps = Vec::with_capacity(depth);
        let mut node = to.clone();
        while depth > 0 {
            let (_, back) = layers[depth][&node].clone();
            let (prev, ei) = back.ok_or_else(|| ConvError::Internal("broken planner back-pointer".into()))?;
            let e = &edges[ei];
            steps.push(PlanStep {
                engine_id: e.engine_id.clone(),
                from: e.from.clone(),
                to: e.to.clone(),
                cost: e.cost,
                lossy: e.lossy,
            });
            node = prev;
            depth -= 1;
        }
        steps.reverse();

        Ok(ConversionPlan {
            source: from.clone(),
            target: to.clone(),
            steps,
            total_cost,
        })
    }

    /// Plans a same-format operation (one step, cheapest provider).
    pub fn plan_operation(&self, format: &FormatId, operation: &str, options: &PlannerOptions) -> Result<ConversionPlan> {
        let providers = self
            .engines
            .operation_providers(self.platform.as_ref(), format, operation)
            .into_iter()
            .filter(|(id, _)| !options.excluded_engines.contains(id));
        let best = providers
            .min_by_key(|(id, cost)| {
                let preferred = options.preferred_engine.as_deref() == Some(id.as_str());
                cost.saturating_sub(if preferred { PREFERRED_BONUS } else { 0 })
            })
            .ok_or_else(|| ConvError::UnsupportedOperation {
                format: format.to_string(),
                operation: operation.to_string(),
            })?;
        Ok(ConversionPlan {
            source: format.clone(),
            target: format.clone(),
            total_cost: best.1.saturating_add(STEP_OVERHEAD),
            steps: vec![PlanStep {
                engine_id: best.0,
                from: format.clone(),
                to: format.clone(),
                cost: best.1,
                lossy: false,
            }],
        })
    }

    /// All formats reachable from `from` within `max_steps` hops (sorted, excluding `from`).
    pub fn reachable_targets(&self, from: &FormatId, options: &PlannerOptions) -> Vec<FormatId> {
        let edges = self.usable_edges(options);
        let mut seen: BTreeSet<FormatId> = BTreeSet::new();
        seen.insert(from.clone());
        let mut frontier = vec![from.clone()];
        for _ in 0..options.max_steps.max(1) {
            let mut next = Vec::new();
            for node in &frontier {
                for e in edges.iter().filter(|e| &e.from == node) {
                    if seen.insert(e.to.clone()) {
                        next.push(e.to.clone());
                    }
                }
            }
            if next.is_empty() {
                break;
            }
            frontier = next;
        }
        seen.remove(from);
        seen.into_iter().collect()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::engine::{Capability, ConversionEngine, EngineContext, EngineDescriptor, EngineJob, EngineKind, EngineOutput};
    use crate::platform::{NativePlatform, PlatformPaths};

    /// Engine with fixed capabilities that fails on `convert` (planner tests only).
    pub struct MockEngine {
        pub id: &'static str,
        pub caps: Vec<Capability>,
    }

    impl ConversionEngine for MockEngine {
        fn descriptor(&self) -> EngineDescriptor {
            EngineDescriptor {
                id: self.id.into(),
                name: self.id.into(),
                version: None,
                kind: EngineKind::Builtin,
            }
        }
        fn capabilities(&self) -> Vec<Capability> {
            self.caps.clone()
        }
        fn convert(&self, _job: &EngineJob, _ctx: &EngineContext<'_>) -> Result<EngineOutput> {
            Err(ConvError::Internal("mock".into()))
        }
    }

    fn planner(engines: Vec<MockEngine>) -> (tempfile::TempDir, ConversionPlanner) {
        let tmp = tempfile::tempdir().unwrap();
        let platform = Arc::new(NativePlatform::new(PlatformPaths::under(tmp.path())).unwrap());
        let mut reg = EngineRegistry::new();
        for e in engines {
            reg.register(Arc::new(e)).unwrap();
        }
        (tmp, ConversionPlanner::new(Arc::new(reg), platform))
    }

    fn sample() -> Vec<MockEngine> {
        vec![
            MockEngine { id: "a", caps: vec![Capability::new("png", "bmp", 5)] },
            MockEngine { id: "b", caps: vec![Capability::new("bmp", "jpeg", 5).lossy()] },
            MockEngine { id: "c", caps: vec![Capability::new("png", "jpeg", 100)] },
        ]
    }

    #[test]
    fn prefers_cheaper_multi_hop_route() {
        let (_t, p) = planner(sample());
        let plan = p.plan(&"png".into(), &"jpeg".into(), &PlannerOptions::default()).unwrap();
        // direct: 100+10 = 110, via bmp: (5+10) + (5+10+20) = 50
        assert_eq!(plan.steps.len(), 2);
        assert_eq!(plan.steps[0].engine_id, "a");
        assert_eq!(plan.steps[1].engine_id, "b");
        assert_eq!(plan.total_cost, 50);
    }

    #[test]
    fn respects_max_steps_and_lossy_flag() {
        let (_t, p) = planner(sample());
        let one = PlannerOptions { max_steps: 1, ..Default::default() };
        let plan = p.plan(&"png".into(), &"jpeg".into(), &one).unwrap();
        assert!(plan.is_direct());
        assert_eq!(plan.steps[0].engine_id, "c");

        let lossless = PlannerOptions { allow_lossy: false, ..Default::default() };
        let plan = p.plan(&"png".into(), &"jpeg".into(), &lossless).unwrap();
        assert_eq!(plan.steps[0].engine_id, "c");
    }

    #[test]
    fn excluded_engines_and_no_route() {
        let (_t, p) = planner(sample());
        let opts = PlannerOptions {
            excluded_engines: vec!["a".into(), "c".into()],
            ..Default::default()
        };
        assert!(matches!(
            p.plan(&"png".into(), &"jpeg".into(), &opts),
            Err(ConvError::NoRoute { .. })
        ));
        assert!(p.plan(&"png".into(), &"png".into(), &PlannerOptions::default()).is_err());
    }

    #[test]
    fn lists_reachable_targets() {
        let (_t, p) = planner(sample());
        let t = p.reachable_targets(&"png".into(), &PlannerOptions::default());
        let names: Vec<&str> = t.iter().map(|f| f.as_str()).collect();
        assert_eq!(names, vec!["bmp", "jpeg"]);
    }
}
