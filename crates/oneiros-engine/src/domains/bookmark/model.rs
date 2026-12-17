use bon::Builder;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::*;

/// A named timeline within a project's canon.
///
/// Each bookmark points to a forked LoroDoc — an independent
/// line of development. The default bookmark is "main".
#[derive(Builder, Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
pub(crate) struct Bookmark {
    #[builder(default)]
    pub(crate) id: BookmarkId,
    #[serde(alias = "brain")]
    pub(crate) project: ProjectName,
    #[builder(into)]
    pub(crate) name: BookmarkName,
    #[builder(default = Timestamp::now())]
    pub(crate) created_at: Timestamp,
}

resource_id!(BookmarkId);
resource_name!(BookmarkName);

impl BookmarkName {
    pub(crate) fn main() -> Self {
        Self::new("main")
    }
}

/// A resolved, immutable cut. Serialize IDs in stable order for host history.
#[derive(Default, Debug, Clone, Deserialize, JsonSchema)]
#[serde(transparent)]
pub(crate) struct EventSet(pub(crate) std::collections::HashSet<EventId>);

impl EventSet {
    pub(crate) fn ordered(&self) -> Vec<EventId> {
        let mut ids: Vec<_> = self.0.iter().copied().collect();
        ids.sort_by_key(|id| id.to_string());
        ids
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum ForkScope {
    Full(EventSet),
    Selected(EventSet),
    Legacy,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum MergeCut {
    Added(EventSet),
    Legacy,
}
impl Serialize for EventSet {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.ordered().serialize(serializer)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum CollectionSource {
    Follow(FollowId),
    Peer {
        peer: PeerName,
        bookmark: BookmarkName,
    },
    Submission(PeerKey),
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum CollectionReceipt {
    Legacy(FollowId),
    Received {
        project: ProjectName,
        bookmark: BookmarkName,
        source: CollectionSource,
        events: EventSet,
    },
}

impl CollectionReceipt {
    pub(crate) fn follow(&self) -> Option<FollowId> {
        match self {
            Self::Legacy(id)
            | Self::Received {
                source: CollectionSource::Follow(id),
                ..
            } => Some(*id),
            Self::Received { .. } => None,
        }
    }
}
