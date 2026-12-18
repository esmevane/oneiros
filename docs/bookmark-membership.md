# Rebuilding a living bookmark

A host can possess a project event without admitting it to every bookmark.
Write A on main, fork alt and side, then write B on main. Merging side into
alt must leave alt at {A}. Replaying the project log would silently add B.

## Durable evidence

Keep content portable. Store local append and import destinations alongside
the project log in the same SQLite transaction. One event can be admitted
to several bookmarks even when an import inserts no new content. This
metadata belongs to the local database and stays out of exports.

Record the exact inherited IDs on BookmarkForked and the IDs contributed
by the source on BookmarkMerged. A full fork snapshots the parent. A
selection is intersected with the parent, including when the result is
empty. A follow starts empty. Collection records the actual received IDs.
Switch selects a workspace and has no effect on membership.

These immutable cuts cost more space for a large fork than a sequence
boundary. They avoid ordering independent host and project logs, referring
to mutable SQLite rowids as permanent watermarks, or consulting the latest
state of a source during recovery. Membership grows by union. A repeated
admission changes nothing. Publish structural changes only after persistence.

## Recovery

Membership is recoverable from the two logs and local attribution. A head
is a cache of the resulting chronicle root. Parent names live in the host
operations. No per-append head event or revision counter is needed.
Resolve IDs to locally stored events, fold in local project sequence order
(last write wins where applicable) and rebuild each named bookmark's
reducers and database. Never substitute all events for an empty set.
Cross-host ordering of concurrent writes remains unresolved.

Legacy logs lack exact historical membership. Freeze the pre-upgrade set
for existing bookmarks once. This preserves content but may over-include
events. Review legacy bookmarks before sharing. Future forks and appends
must never expand that baseline. Missing referenced content is an error.

Exercise divergent forks, identity and nontrivial merges, scoped forks,
restart, repeated replay, imports, collection, submission and legacy data.
Check derived membership against durable evidence independently of the
in-memory active bookmark.

## Implementation and review

A bookmark ID identifies one lifetime of a name. Recreating the name starts a
new cut. The host log supplies that cut and subsequent merge additions.
The project database supplies local admissions keyed by bookmark ID and
event ID. Back up the whole project database alongside the host database.
A portable content export alone cannot restore local membership.

A collection can span many project transactions. The receiver commits each
event with its admission, then emits a collection receipt and advances any
follow checkpoint after the batch arrives. An interruption can leave a
partial set. A retry compares actual roots and picks up the missing IDs.
An empty result never implies permission to include the whole project.

Bookmark tickets identify the shared bookmark even while another is active.
A project ticket can request a named remote bookmark on a direct pull. Both
peers should use the updated engine for that operation. An older responder
can ignore the new target field and use its active bookmark.

Replay holds an exclusive lock for the named bookmark. Ordinary projection
and chronicle actors can advance independently under shared access. Each
projection transaction records its applied IDs in projected_events. A
chronicle update commits its nodes and head together before publishing the
in-memory root. Startup validates cached roots against event IDs and content
hashes and can regenerate missing nodes. The doctor check compares applied
IDs and HAMT contents to durable membership. It cannot detect an arbitrary
edit to an individual derived row that leaves the applied IDs intact.

Run the focused cases with `cargo test -p oneiros-engine workflows::versioning`.
The distribution suite also exercises a shared slice while the parent is
active. The doctor workflow removes a projection receipt to check detection.
Large-project startup time and the cost of storing full fork cuts still
need measurement.
