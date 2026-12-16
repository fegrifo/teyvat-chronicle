use crate::TimelinePhase;

/// Historical limited-time event definition reconstructed server-side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoricalEvent {
    pub event_id: u32,
    pub phase_ordinal: u32,
    pub title: String,
    pub quest_ids: Vec<u32>,
    pub reward_item_ids: Vec<u32>,
    /// True when the original event UI was removed from the target client and adapted via quests/NPCs.
    pub adapted_server_side: bool,
}

/// Return historical events available for the given campaign era.
pub fn events_for_phase(phase: &TimelinePhase) -> Vec<HistoricalEvent> {
    let catalog = vec![
        HistoricalEvent {
            event_id: 1001,
            phase_ordinal: 101,
            title: "Unreconciled Stars".to_string(),
            quest_ids: vec![41111, 41112, 41113],
            reward_item_ids: vec![10000031, 104001], // Fischl + Crown of Insight
            adapted_server_side: true,
        },
        HistoricalEvent {
            event_id: 1002,
            phase_ordinal: 102,
            title: "The Chalk Prince and the Dragon".to_string(),
            quest_ids: vec![41211, 41212],
            reward_item_ids: vec![11413, 104001], // Festering Desire + Crown
            adapted_server_side: true,
        },
        HistoricalEvent {
            event_id: 1003,
            phase_ordinal: 103,
            title: "Lantern Rite (1.3)".to_string(),
            quest_ids: vec![41311, 41312],
            reward_item_ids: vec![104001],
            adapted_server_side: true,
        },
    ];

    let ord = phase.ordinal();
    catalog
        .into_iter()
        .filter(|ev| ev.phase_ordinal == ord)
        .collect()
}
