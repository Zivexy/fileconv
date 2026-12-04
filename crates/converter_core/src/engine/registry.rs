use std::collections::BTreeMap;
use std::sync::Arc;

use tracing::debug;

use super::{ConversionEngine, EngineAvailability, EngineDescriptor};
use crate::error::{ConvError, Result};
use crate::format::FormatId;
use crate::platform::PlatformAdapter;

/// A usable hop in the conversion graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConversionEdge {
    pub engine_id: String,
    pub from: FormatId,
    pub to: FormatId,
    pub cost: u32,
    pub lossy: bool,
}

#[derive(Default)]
pub struct EngineRegistry {
    engines: BTreeMap<String, Arc<dyn ConversionEngine>>,
}

impl EngineRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, engine: Arc<dyn ConversionEngine>) -> Result<()> {
        let id = engine.descriptor().id;
        if self.engines.contains_key(&id) {
            return Err(ConvError::InvalidRequest(format!("engine '{id}' is already registered")));
        }
        self.engines.insert(id, engine);
        Ok(())
    }

    pub fn get(&self, id: &str) -> Result<Arc<dyn ConversionEngine>> {
        self.engines
            .get(id)
            .cloned()
            .ok_or_else(|| ConvError::EngineNotFound(id.to_string()))
    }

    pub fn len(&self) -> usize {
        self.engines.len()
    }

    pub fn is_empty(&self) -> bool {
        self.engines.is_empty()
    }

    pub fn engines(&self) -> impl Iterator<Item = &Arc<dyn ConversionEngine>> {
        self.engines.values()
    }

    pub fn descriptors(&self) -> Vec<EngineDescriptor> {
        self.engines.values().map(|e| e.descriptor()).collect()
    }

    pub fn refresh_all(&self) {
        for engine in self.engines.values() {
            engine.refresh();
        }
    }

    /// Available engines offering `operation` on `format`, as `(engine_id, cost)`.
    pub fn operation_providers(
        &self,
        platform: &dyn PlatformAdapter,
        format: &FormatId,
        operation: &str,
    ) -> Vec<(String, u32)> {
        let mut out = Vec::new();
        for engine in self.engines.values() {
            if !engine.availability(platform).is_available() {
                continue;
            }
            for op in engine.operations() {
                if &op.format == format && op.name == operation {
                    out.push((engine.descriptor().id, op.cost));
                }
            }
        }
        out
    }

    /// Available engines able to render a preview for `format`, cheapest first.
    pub fn thumbnail_providers(&self, platform: &dyn PlatformAdapter, format: &FormatId) -> Vec<(String, u32)> {
        let mut out = Vec::new();
        for engine in self.engines.values() {
            if !engine.availability(platform).is_available() {
                continue;
            }
            for cap in engine.thumbnail_formats() {
                if &cap.format == format {
                    out.push((engine.descriptor().id, cap.cost));
                }
            }
        }
        out.sort_by_key(|(_, cost)| *cost);
        out
    }

    /// Every format some available engine can preview.
    pub fn thumbnail_formats(&self, platform: &dyn PlatformAdapter) -> Vec<FormatId> {
        let mut set = std::collections::BTreeSet::new();
        for engine in self.engines.values() {
            if engine.availability(platform).is_available() {
                for cap in engine.thumbnail_formats() {
                    set.insert(cap.format);
                }
            }
        }
        set.into_iter().collect()
    }

    /// Edges of all engines that are currently available on this platform.
    pub fn edges(&self, platform: &dyn PlatformAdapter) -> Vec<ConversionEdge> {
        let mut edges = Vec::new();
        for engine in self.engines.values() {
            let id = engine.descriptor().id;
            if let EngineAvailability::Unavailable(reason) = engine.availability(platform) {
                debug!(engine = %id, %reason, "engine skipped: unavailable");
                continue;
            }
            for cap in engine.capabilities() {
                edges.push(ConversionEdge {
                    engine_id: id.clone(),
                    from: cap.from,
                    to: cap.to,
                    cost: cap.cost,
                    lossy: cap.lossy,
                });
            }
        }
        edges
    }
}
