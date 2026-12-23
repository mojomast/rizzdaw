//! Immutable projection for both virtual banks. Only routing and order live
//! here: meter frames, selection, gestures and strip elements stay live.
use super::*;
use std::sync::Weak;

#[cfg(feature = "workspace-experimental")]
#[derive(Clone, Copy)]
pub(super) struct Feed {
    pub source: TrackId,
    pub index: usize,
    pub slot: SendSlot,
}

pub(super) struct Projection {
    document: Weak<rizz_core::Document>,
    revision: u64,
    folded: HashSet<TrackId>,
    expanded: HashSet<TrackId>,
    pub channels: Vec<usize>,
    pub returns: Vec<usize>,
    pub order: Vec<MixerStrip>,
    pub routes: Vec<RoutingStrip>,
    #[cfg(feature = "workspace-experimental")]
    pub incoming: HashMap<TrackId, Vec<Feed>>,
    routes_by_id: HashMap<TrackId, usize>,
    rows: usize,
    routing_height: f32,
}

impl Projection {
    pub fn for_view(s: &Studio) -> Arc<Self> {
        let doc = s.song.doc();
        let revision = s.song.ctl.document_revision();
        let mut cache = s.mix.bank.borrow_mut();
        if WORKSPACE
            && let Some(bank) = cache.as_ref()
            && bank.revision == revision
            && bank.document.as_ptr() == Arc::as_ptr(doc)
            && bank.folded == s.mix.folded_groups
            && bank.expanded == s.mix.expanded_sends
        {
            return bank.clone();
        }
        // Reopening can reuse a revision, undo can reuse a snapshot. A weak
        // reference pins the identity, not the old project's contents.
        let tracks = doc.tracks();
        let (channels, returns) = arrange_mixer_channels(tracks, &s.mix.folded_groups);
        let routes = s.song.ctl.mixer_strips();
        #[cfg(feature = "workspace-experimental")]
        let incoming = {
            let mut feeds = HashMap::<_, Vec<_>>::new();
            for route in &routes {
                for (index, &slot) in route.sends.iter().enumerate() {
                    feeds.entry(slot.target).or_default().push(Feed {
                        source: route.track,
                        index,
                        slot,
                    });
                }
            }
            feeds
        };
        let routes_by_id: HashMap<_, _> = routes
            .iter()
            .enumerate()
            .map(|(i, strip)| (strip.track, i))
            .collect();
        let mut order = Vec::with_capacity(channels.len() + returns.len() + 1);
        let mut rows = control_rows(true, None, false, None).len();
        let mut routing_height = 0.0_f32;
        for &index in channels.iter().chain(&returns) {
            let id = tracks[index].id();
            order.push(MixerStrip::Track(id));
            // Invalid patches may be missing from the controller projection.
            let route = routes_by_id.get(&id).map(|&i| &routes[i]);
            let expanded = s.mix.expanded_sends.contains(&id);
            let layout = route.map(|r| routing_layout(r, expanded, f32::INFINITY));
            rows = rows.max(control_rows(false, route, expanded, layout).len());
            if let Some(layout) = layout {
                routing_height = routing_height.max(layout.viewport_height);
            }
        }
        order.push(MixerStrip::Master);
        let bank = Arc::new(Self {
            document: Arc::downgrade(doc),
            revision,
            folded: s.mix.folded_groups.clone(),
            expanded: s.mix.expanded_sends.clone(),
            channels,
            returns,
            order,
            routes,
            #[cfg(feature = "workspace-experimental")]
            incoming,
            routes_by_id,
            rows,
            routing_height,
        });
        if WORKSPACE {
            *cache = Some(bank.clone());
        }
        bank
    }

    pub fn route(&self, id: TrackId) -> Option<&RoutingStrip> {
        self.routes_by_id.get(&id).map(|&i| &self.routes[i])
    }

    pub fn row_count(&self, height: f32) -> usize {
        if routing_budget(height) == 0.0 {
            control_rows(self.order.len() == 1, None, false, None).len()
        } else {
            self.rows
        }
    }

    /// Align the two rulers across channels, returns and master. A long
    /// expanded send list scrolls within three slots rather than shrinking
    /// the entire bank's faders. Reserve one slot for the output readout.
    pub fn routing_height(&self, height: f32) -> f32 {
        if !WORKSPACE || self.routing_height == 0.0 {
            return 0.0;
        }
        let pinned = 2.0 * (ROUTE_ROW_H + ROUTE_GAP);
        self.routing_height
            .clamp(
                pinned + routing_content_height(1),
                pinned + routing_content_height(3),
            )
            .min(routing_budget(height))
    }
}
