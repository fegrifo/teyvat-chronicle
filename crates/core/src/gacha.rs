use crate::{CampaignStore, CoreError, TimelinePhase};

/// Definition of a chronological gacha banner tied to a timeline era.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChronologicalBanner {
    pub banner_id: u32,
    pub min_phase_ordinal: u32,
    pub max_phase_ordinal: u32,
    pub featured_5_star: u32,
    pub featured_4_stars: [u32; 3],
    pub standard_5_stars: Vec<u32>,
    pub standard_4_stars: Vec<u32>,
}

/// Result of a single chronological gacha pull.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GachaPullResult {
    pub item_id: u32,
    pub rarity: u8,
    pub pity_4: u16,
    pub pity_5: u16,
    pub won_50_50: bool,
}

/// Stateful pity tracker for a campaign's gacha pulls.
#[derive(Debug, Clone, Default)]
pub struct GachaPityState {
    pub pity_4: u16,
    pub pity_5: u16,
    pub guaranteed_featured_5: bool,
    rng_state: u64,
}

impl GachaPityState {
    /// Create a new pity tracker with a deterministic or time-based seed.
    pub fn with_seed(seed: u64) -> Self {
        Self {
            pity_4: 0,
            pity_5: 0,
            guaranteed_featured_5: false,
            rng_state: if seed == 0 { 0x9E37_79B9_7F4A_7C15 } else { seed },
        }
    }

    fn next_u32(&mut self) -> u32 {
        // xorshift64*
        let mut x = self.rng_state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.rng_state = x;
        ((x.wrapping_mul(0x2545_F491_4F6C_DD1D)) >> 32) as u32
    }

    fn next_unit_f64(&mut self) -> f64 {
        (self.next_u32() as f64) / (u32::MAX as f64)
    }
}

/// Return historical banners active for the given campaign era.
pub fn active_banners_for_phase(phase: &TimelinePhase) -> Vec<ChronologicalBanner> {
    let all = vec![
        ChronologicalBanner {
            banner_id: 1001,
            min_phase_ordinal: 100,
            max_phase_ordinal: 100,
            featured_5_star: 10000022, // Venti (1.0)
            featured_4_stars: [10000032, 10000031, 10000023], // Barbara, Fischl, Xiangling
            standard_5_stars: vec![10000003, 10000016, 10000035, 10000041, 10000042],
            standard_4_stars: vec![10000014, 10000020, 10000024, 10000025, 10000027],
        },
        ChronologicalBanner {
            banner_id: 1101,
            min_phase_ordinal: 101,
            max_phase_ordinal: 101,
            featured_5_star: 10000033, // Tartaglia (1.1)
            featured_4_stars: [10000039, 10000027, 10000024], // Diona, Ningguang, Beidou
            standard_5_stars: vec![10000003, 10000016, 10000035, 10000041, 10000042],
            standard_4_stars: vec![10000014, 10000020, 10000023, 10000025, 10000031],
        },
        ChronologicalBanner {
            banner_id: 4001,
            min_phase_ordinal: 400,
            max_phase_ordinal: 400,
            featured_5_star: 10000084, // Lyney (4.0)
            featured_4_stars: [10000083, 10000032, 10000034],
            standard_5_stars: vec![10000003, 10000016, 10000035, 10000041, 10000042, 10000069, 10000079],
            standard_4_stars: vec![10000014, 10000020, 10000024, 10000025, 10000027],
        },
    ];

    let ord = phase.ordinal();
    all.into_iter()
        .filter(|b| ord >= b.min_phase_ordinal && ord <= b.max_phase_ordinal)
        .collect()
}

/// Execute a single gacha pull with authentic 4★/5★ pity + 50/50 rules and persist it.
pub fn execute_gacha_pull(
    store: &CampaignStore,
    campaign_id: i64,
    banner: &ChronologicalBanner,
    state: &mut GachaPityState,
) -> Result<GachaPullResult, CoreError> {
    state.pity_4 += 1;
    state.pity_5 += 1;

    // 5-star rate: 0.6% base, soft pity ramping from pull 74, hard pity at 90.
    let rate_5 = if state.pity_5 >= 90 {
        1.0
    } else if state.pity_5 >= 74 {
        0.006 + (f64::from(state.pity_5 - 73) * 0.06)
    } else {
        0.006
    };

    let roll = state.next_unit_f64();
    let result = if roll < rate_5 {
        let won_50_50 = if state.guaranteed_featured_5 {
            state.guaranteed_featured_5 = false;
            true
        } else {
            let win = (state.next_u32() % 2) == 0;
            if !win {
                state.guaranteed_featured_5 = true;
            }
            win
        };
        let item_id = if won_50_50 || banner.standard_5_stars.is_empty() {
            banner.featured_5_star
        } else {
            let idx = (state.next_u32() as usize) % banner.standard_5_stars.len();
            banner.standard_5_stars[idx]
        };
        state.pity_5 = 0;
        GachaPullResult {
            item_id,
            rarity: 5,
            pity_4: state.pity_4,
            pity_5: state.pity_5,
            won_50_50,
        }
    } else if state.pity_4 >= 10 || roll < rate_5 + 0.051 {
        let idx = (state.next_u32() as usize) % banner.featured_4_stars.len();
        let item_id = banner.featured_4_stars[idx];
        state.pity_4 = 0;
        GachaPullResult {
            item_id,
            rarity: 4,
            pity_4: state.pity_4,
            pity_5: state.pity_5,
            won_50_50: false,
        }
    } else {
        let item_id = 11301; // 3-star Cool Steel fallback
        GachaPullResult {
            item_id,
            rarity: 3,
            pity_4: state.pity_4,
            pity_5: state.pity_5,
            won_50_50: false,
        }
    };

    store.record_gacha_pull(
        campaign_id,
        banner.banner_id,
        result.item_id,
        result.rarity,
        result.pity_4,
        result.pity_5,
    )?;

    Ok(result)
}

/// Banner categories supported by the `7.2.0` Wish engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BannerKind {
    BeginnersNoelle,
    StandardWanderlust,
    CharacterEvent,
    WeaponEvent,
    ChronicledWish,
}

/// Extensible pool configuration for any Wish banner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GachaPoolConfig {
    pub banner_id: u32,
    pub kind: BannerKind,
    pub featured_5_stars: Vec<u32>,
    pub featured_4_stars: Vec<u32>,
    pub standard_5_stars: Vec<u32>,
    pub standard_4_stars: Vec<u32>,
    pub fate_point_target: Option<u32>,
}

/// Standard 5-star characters eligible for the New-Player Free 5-Star Selector:
/// Jean, Diluc, Mona, Keqing, Qiqi, Tighnari, Dehya, Yumemizuki Mizuki.
pub const STANDARD_5_STAR_SELECTOR_POOL: [u32; 8] = [
    10000003, // Jean
    10000016, // Diluc
    10000041, // Mona
    10000042, // Keqing
    10000035, // Qiqi
    10000069, // Tighnari
    10000079, // Dehya
    10000109, // Yumemizuki Mizuki
];

/// Full Wish state across Beginners', Standard, Event/Weapon/Chronicled banners, and Free 5★ Selector.
#[derive(Debug, Clone)]
pub struct FullGachaState {
    pub pity: GachaPityState,
    pub beginners_pulls_used: u8,
    pub fate_points: u8,
    pub starglitter: u32,
    pub stardust: u32,
    pub claimed_standard_selector: bool,
}

impl FullGachaState {
    pub fn with_seed(seed: u64) -> Self {
        Self {
            pity: GachaPityState::with_seed(seed),
            beginners_pulls_used: 0,
            fate_points: 0,
            starglitter: 0,
            stardust: 0,
            claimed_standard_selector: false,
        }
    }
}

/// Execute a 10-pull on any `7.2.0` banner (Beginners' Wish guarantees Noelle `10000034` in the first 10-pull
/// and closes after 20 pulls; Event/Weapon/Chronicled enforce 50/50 + Fate Points; awards Starglitter/Stardust).
pub fn execute_banner_ten_pull(
    store: &CampaignStore,
    campaign_id: i64,
    pool: &GachaPoolConfig,
    state: &mut FullGachaState,
) -> Result<Vec<GachaPullResult>, CoreError> {
    if pool.kind == BannerKind::BeginnersNoelle && state.beginners_pulls_used >= 20 {
        return Ok(Vec::new());
    }
    let mut results = Vec::with_capacity(10);
    let is_first_beginners_ten =
        pool.kind == BannerKind::BeginnersNoelle && state.beginners_pulls_used == 0;

    for i in 0..10 {
        if is_first_beginners_ten && i == 9 && !results.iter().any(|r: &GachaPullResult| r.item_id == 10000034) {
            state.pity.pity_4 = 0;
            state.pity.pity_5 += 1;
            let res = GachaPullResult {
                item_id: 10000034, // Noelle guaranteed on Beginners' Wish first 10-pull
                rarity: 4,
                pity_4: 0,
                pity_5: state.pity.pity_5,
                won_50_50: true,
            };
            state.starglitter += 2;
            store.record_gacha_pull(campaign_id, pool.banner_id, res.item_id, res.rarity, res.pity_4, res.pity_5)?;
            results.push(res);
            continue;
        }

        state.pity.pity_4 += 1;
        state.pity.pity_5 += 1;
        let hard_pity = if pool.kind == BannerKind::WeaponEvent { 80 } else { 90 };
        let soft_start = if pool.kind == BannerKind::WeaponEvent { 63 } else { 74 };
        let rate_5 = if state.pity.pity_5 >= hard_pity {
            1.0
        } else if state.pity.pity_5 >= soft_start {
            0.006 + (f64::from(state.pity.pity_5 - (soft_start - 1)) * 0.06)
        } else {
            0.006
        };
        let roll = state.pity.next_unit_f64();

        let res = if roll < rate_5 {
            let max_fate = if pool.kind == BannerKind::WeaponEvent { 1 } else { 2 };
            let target_id = pool
                .fate_point_target
                .or_else(|| pool.featured_5_stars.first().copied())
                .unwrap_or(10000003);
            let won_50_50 = if pool.kind == BannerKind::StandardWanderlust
                || pool.kind == BannerKind::BeginnersNoelle
            {
                false
            } else if state.fate_points >= max_fate || state.pity.guaranteed_featured_5 {
                state.pity.guaranteed_featured_5 = false;
                state.fate_points = 0;
                true
            } else {
                let win = (state.pity.next_u32() % 2) == 0;
                if !win {
                    state.pity.guaranteed_featured_5 = true;
                    state.fate_points = state.fate_points.saturating_add(1);
                }
                win
            };
            let item_id = if won_50_50 {
                target_id
            } else if !pool.standard_5_stars.is_empty() {
                let idx = (state.pity.next_u32() as usize) % pool.standard_5_stars.len();
                pool.standard_5_stars[idx]
            } else {
                target_id
            };
            state.pity.pity_5 = 0;
            state.starglitter += 10;
            GachaPullResult {
                item_id,
                rarity: 5,
                pity_4: state.pity.pity_4,
                pity_5: 0,
                won_50_50,
            }
        } else if state.pity.pity_4 >= 10 || roll < rate_5 + 0.051 {
            let pool_4 = if !pool.featured_4_stars.is_empty() {
                &pool.featured_4_stars
            } else {
                &pool.standard_4_stars
            };
            let idx = (state.pity.next_u32() as usize) % pool_4.len().max(1);
            let item_id = pool_4.get(idx).copied().unwrap_or(10000034);
            state.pity.pity_4 = 0;
            state.starglitter += 2;
            GachaPullResult {
                item_id,
                rarity: 4,
                pity_4: 0,
                pity_5: state.pity.pity_5,
                won_50_50: false,
            }
        } else {
            state.stardust += 15;
            GachaPullResult {
                item_id: 11301,
                rarity: 3,
                pity_4: state.pity.pity_4,
                pity_5: state.pity.pity_5,
                won_50_50: false,
            }
        };
        store.record_gacha_pull(campaign_id, pool.banner_id, res.item_id, res.rarity, res.pity_4, res.pity_5)?;
        results.push(res);
    }

    if pool.kind == BannerKind::BeginnersNoelle {
        state.beginners_pulls_used = state.beginners_pulls_used.saturating_add(10);
    }
    Ok(results)
}

/// Claim the one-time Free Standard 5-Star Selector (available once `ar_level >= 5`).
pub fn claim_standard_5_star_selector(
    store: &CampaignStore,
    campaign_id: i64,
    state: &mut FullGachaState,
    chosen_avatar_id: u32,
    ar_level: u32,
) -> Result<bool, CoreError> {
    if ar_level < 5
        || state.claimed_standard_selector
        || !STANDARD_5_STAR_SELECTOR_POOL.contains(&chosen_avatar_id)
    {
        return Ok(false);
    }
    store.upsert_avatar(
        campaign_id,
        &crate::AvatarRecord {
            avatar_id: chosen_avatar_id,
            level: 1,
            exp: 0,
            ascension: 0,
            constellation: 0,
            hp: 1000,
            energy: 0,
            skill_levels_json: "{}".to_string(),
        },
    )?;
    store.append_event_log(
        campaign_id,
        0,
        &crate::CoreEventKind::ItemCollected {
            item_id: chosen_avatar_id,
            count: 1,
        },
    )?;
    state.claimed_standard_selector = true;
    Ok(true)
}
