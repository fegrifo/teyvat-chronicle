use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

use crate::object_world::Vec3;
use crate::CoreError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum QuestStageStatus {
    Pending,
    Active,
    Completed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuestEventTrigger {
    pub id: String,
    pub parent_quest_id: u32,
    pub quest_id: u32,
    pub title: String,
    pub description: String,
    pub scene_id: u32,
    pub pos: Vec3,
    pub radius_sq: f32,
    pub status: QuestStageStatus,
    pub next_quest_id: Option<u32>,
    pub grant_avatar_id: Option<u32>,
}

/// Clean-room spatial quest orchestrator driven purely by coordinates, state transitions, and descriptions.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct QuestOrchestrator {
    pub stages: Vec<QuestEventTrigger>,
}

impl QuestOrchestrator {
    pub fn prologue_act1_default() -> Self {
        Self {
            stages: vec![
                QuestEventTrigger {
                    id: "prologue_35104_beach".to_string(),
                    parent_quest_id: 351,
                    quest_id: 35104,
                    title: "Prólogo Ato 1 (35104) — Praia Inicial".to_string(),
                    description: "Início na praia após a cutscene inicial.".to_string(),
                    scene_id: 3,
                    pos: Vec3::new(2740.35, 194.51, -1720.01),
                    radius_sq: 22.0 * 22.0,
                    status: QuestStageStatus::Active,
                    next_quest_id: Some(35101),
                    grant_avatar_id: None,
                },
                QuestEventTrigger {
                    id: "prologue_35101_trail".to_string(),
                    parent_quest_id: 351,
                    quest_id: 35101,
                    title: "Prólogo Ato 1 (35101) — Caminho para a Estátua".to_string(),
                    description: "Subir em direção ao mirante e à Estátua dos Sete.".to_string(),
                    scene_id: 3,
                    pos: Vec3::new(2655.0, 204.0, -1520.0),
                    radius_sq: 35.0 * 35.0,
                    status: QuestStageStatus::Pending,
                    next_quest_id: Some(35205),
                    grant_avatar_id: None,
                },
                QuestEventTrigger {
                    id: "prologue_35205_statue".to_string(),
                    parent_quest_id: 352,
                    quest_id: 35205,
                    title: "Prólogo Ato 1 (35205) — Estátua dos Sete (Starfell Lake)".to_string(),
                    description: "Ressoar com Anemo na Estátua dos Sete (Goddess_3003).".to_string(),
                    scene_id: 3,
                    pos: Vec3::new(2566.12, 214.09, -1323.47),
                    radius_sq: 28.0 * 28.0,
                    status: QuestStageStatus::Pending,
                    next_quest_id: Some(35301),
                    grant_avatar_id: None,
                },
                QuestEventTrigger {
                    id: "prologue_35301_forest".to_string(),
                    parent_quest_id: 353,
                    quest_id: 35301,
                    title: "Prólogo Ato 1 (35301) — Treino Anemo & Floresta".to_string(),
                    description: "Seguir pela floresta após ressoar com Anemo.".to_string(),
                    scene_id: 3,
                    pos: Vec3::new(2530.0, 215.0, -1355.0),
                    radius_sq: 25.0 * 25.0,
                    status: QuestStageStatus::Pending,
                    next_quest_id: Some(35402),
                    grant_avatar_id: None,
                },
                QuestEventTrigger {
                    id: "prologue_35402_amber_join".to_string(),
                    parent_quest_id: 354,
                    quest_id: 35402,
                    title: "Prólogo Ato 1 (35402) — Surgimento da Amber".to_string(),
                    description: "Amber aparece no fim da floresta (group 133003079) e entra na equipe (itemId 1021)."
                        .to_string(),
                    scene_id: 3,
                    pos: Vec3::new(2503.88, 215.54, -1385.58),
                    radius_sq: 28.0 * 28.0,
                    status: QuestStageStatus::Pending,
                    next_quest_id: None,
                    grant_avatar_id: Some(10000021),
                },
            ],
        }
    }

    /// Parse spatial quest triggers authored in `docs/markers/quests_scene_*.md`.
    pub fn load_markdown_markers(&mut self, md_text: &str) -> usize {
        let mut added = 0usize;
        let mut cur_title: Option<String> = None;
        let mut cur_scene: Option<u32> = None;
        let mut cur_pos: Option<Vec3> = None;
        let mut cur_desc: Option<String> = None;

        let flush = |stages: &mut Vec<QuestEventTrigger>,
                     added: &mut usize,
                     title: &mut Option<String>,
                     scene: &mut Option<u32>,
                     pos: &mut Option<Vec3>,
                     desc: &mut Option<String>| {
            if let (Some(t), Some(s), Some(p), Some(d)) =
                (title.take(), scene.take(), pos.take(), desc.take())
            {
                if p.x.abs() > 0.01 || p.z.abs() > 0.01 {
                    let custom_id = format!("md_{}_{}", s, stages.len() + 1);
                    let qid = 90_000 + stages.len() as u32 + 1;
                    stages.push(QuestEventTrigger {
                        id: custom_id,
                        parent_quest_id: 900,
                        quest_id: qid,
                        title: t,
                        description: d,
                        scene_id: s,
                        pos: p,
                        radius_sq: 16.0 * 16.0,
                        status: QuestStageStatus::Active,
                        next_quest_id: None,
                        grant_avatar_id: None,
                    });
                    *added += 1;
                }
            }
        };

        for raw in md_text.lines() {
            let line = raw.trim();
            if let Some(rest) = line.strip_prefix("## ") {
                flush(
                    &mut self.stages,
                    &mut added,
                    &mut cur_title,
                    &mut cur_scene,
                    &mut cur_pos,
                    &mut cur_desc,
                );
                cur_title = Some(rest.trim().to_string());
            } else if line.contains("**Posição:**") {
                if let Some(sc) = extract_kv_u32(line, "scene=") {
                    cur_scene = Some(sc);
                }
                if let (Some(x), Some(y), Some(z)) = (
                    extract_kv_f32(line, "x="),
                    extract_kv_f32(line, "y="),
                    extract_kv_f32(line, "z="),
                ) {
                    cur_pos = Some(Vec3::new(x, y, z));
                }
            } else if let Some(idx) = line.find("**Descrição:**") {
                let d = line[idx + "**Descrição:**".len()..].trim().to_string();
                cur_desc = Some(d);
            }
        }
        flush(
            &mut self.stages,
            &mut added,
            &mut cur_title,
            &mut cur_scene,
            &mut cur_pos,
            &mut cur_desc,
        );
        added
    }

    /// Evaluate spatial quest triggers at `pos` and advance quest progression.
    /// If the player reaches a later stage directly, earlier stages are auto-completed so the chain never stalls.
    pub fn tick(&mut self, scene_id: u32, pos: Vec3) -> Vec<QuestEventTrigger> {
        let mut completed = Vec::new();
        let hit_idx = self.stages.iter().position(|s| {
            s.status != QuestStageStatus::Completed
                && s.scene_id == scene_id
                && s.pos.dist_sq_xz(pos) <= s.radius_sq
        });

        let Some(idx) = hit_idx else {
            return completed;
        };

        let mut next_to_activate = None;
        for (i, stage) in self.stages.iter_mut().enumerate() {
            if i <= idx && stage.status != QuestStageStatus::Completed && stage.scene_id == scene_id
            {
                stage.status = QuestStageStatus::Completed;
                next_to_activate = stage.next_quest_id;
                completed.push(stage.clone());
            }
        }

        if let Some(next_id) = next_to_activate {
            if let Some(next) = self
                .stages
                .iter_mut()
                .find(|s| s.quest_id == next_id && s.status == QuestStageStatus::Pending)
            {
                next.status = QuestStageStatus::Active;
            }
        }

        completed
    }

    pub fn active_stage(&self) -> Option<&QuestEventTrigger> {
        self.stages
            .iter()
            .find(|s| s.status == QuestStageStatus::Active)
    }
}

fn extract_kv_u32(line: &str, key: &str) -> Option<u32> {
    let start = line.find(key)? + key.len();
    let token: String = line[start..]
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    token.parse().ok()
}

fn extract_kv_f32(line: &str, key: &str) -> Option<f32> {
    let start = line.find(key)? + key.len();
    let token: String = line[start..]
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '-')
        .collect();
    token.parse().ok()
}

/// Condition rule parsed from `BinOutput/Quest/*.json` `finishCond`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum QuestCondRule {
    FinishPlot(u32),
    CompleteTalk(u32),
    TriggerFire(u32),
    UnlockTransPoint(u32, u32),
    SkillUsed(u32),
    LuaNotify(String),
}

/// Side effect parsed from `BinOutput/Quest/*.json` `finishExec` / `gainItems`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum QuestFinishEffect {
    UnlockPoint(u32, u32),
    UnlockArea(u32, u32),
    GrantAnemoElement,
    SetOpenState(u32, u32),
    GrantAvatar(u32),
    RefreshGroupSuite(u32, u32, u32),
}

/// Runtime event fed from protocol handlers into `RealQuestEngine`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuestEventInput {
    FinishPlot(u32),
    CompleteTalk(u32),
    TriggerFire(u32),
    UnlockTransPoint(u32, u32),
    SkillUsed(u32),
    LuaNotify(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RealSubQuest {
    pub main_id: u32,
    pub sub_id: u32,
    pub order: u32,
    pub accept_cond_subs: Vec<u32>,
    pub finish_conds: Vec<QuestCondRule>,
    pub satisfied: Vec<bool>,
    pub effects: Vec<QuestFinishEffect>,
    pub state: QuestStageStatus,
}

#[derive(Debug, Clone, Default)]
pub struct QuestEngineTickResult {
    pub changed_subs: Vec<(u32, u32, QuestStageStatus)>,
    pub effects: Vec<QuestFinishEffect>,
    pub completed_main_ids: Vec<u32>,
}

/// Data-driven quest state machine loaded directly from `BinOutput/Quest/{id}.json`.
#[derive(Debug, Clone, Default)]
pub struct RealQuestEngine {
    pub subs: Vec<RealSubQuest>,
}

impl RealQuestEngine {
    /// Load quests in exact `main_ids` order from `BinOutput/Quest/{id}.json`.
    pub fn load_from_bin_output_dir(dir: &Path, main_ids: &[u32]) -> Result<Self, CoreError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct JsonCond {
            #[serde(default, rename = "type")]
            cond_type: Option<String>,
            #[serde(default)]
            param: Vec<i64>,
            #[serde(default)]
            param_str: String,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct JsonExec {
            #[serde(default, rename = "type")]
            exec_type: Option<String>,
            #[serde(default)]
            param: Vec<serde_json::Value>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct JsonGainItem {
            #[serde(default)]
            item_id: u32,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct JsonSubQuest {
            sub_id: u32,
            #[serde(default)]
            order: u32,
            #[serde(default)]
            accept_cond: Vec<JsonCond>,
            #[serde(default)]
            finish_cond: Vec<JsonCond>,
            #[serde(default)]
            finish_exec: Vec<JsonExec>,
            #[serde(default)]
            gain_items: Option<Vec<JsonGainItem>>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct JsonMainQuest {
            id: u32,
            #[serde(default)]
            sub_quests: Vec<JsonSubQuest>,
        }

        let mut engine = Self { subs: Vec::new() };
        for &mid in main_ids {
            let path = dir.join(format!("{mid}.json"));
            if !path.is_file() {
                continue;
            }
            let bytes = fs::read(path)?;
            let main_q: JsonMainQuest = serde_json::from_slice(&bytes)?;
            let mut sorted_subs = main_q.sub_quests;
            sorted_subs.sort_by_key(|s| s.order);

            for s in sorted_subs {
                let mut accept_cond_subs = Vec::new();
                for ac in s.accept_cond {
                    if ac.cond_type.as_deref() == Some("QUEST_COND_STATE_EQUAL")
                        && ac.param.len() >= 2
                        && ac.param[1] == 3
                    {
                        accept_cond_subs.push(ac.param[0] as u32);
                    }
                }

                let mut finish_conds = Vec::new();
                for fc in s.finish_cond {
                    let p0 = fc.param.first().copied().unwrap_or(0) as u32;
                    let p1 = fc.param.get(1).copied().unwrap_or(0) as u32;
                    match fc.cond_type.as_deref() {
                        Some("QUEST_CONTENT_FINISH_PLOT") => {
                            finish_conds.push(QuestCondRule::FinishPlot(p0));
                        }
                        Some("QUEST_CONTENT_COMPLETE_TALK") => {
                            finish_conds.push(QuestCondRule::CompleteTalk(p0));
                        }
                        Some("QUEST_CONTENT_TRIGGER_FIRE") => {
                            finish_conds.push(QuestCondRule::TriggerFire(p0));
                        }
                        Some("QUEST_CONTENT_UNLOCK_TRANS_POINT") => {
                            finish_conds.push(QuestCondRule::UnlockTransPoint(p0, p1));
                        }
                        Some("QUEST_CONTENT_SKILL") => {
                            finish_conds.push(QuestCondRule::SkillUsed(p0));
                        }
                        Some("QUEST_CONTENT_LUA_NOTIFY") => {
                            finish_conds.push(QuestCondRule::LuaNotify(fc.param_str));
                        }
                        _ => {}
                    }
                }

                let mut effects = Vec::new();
                for fe in s.finish_exec {
                    let as_u32 = |v: &serde_json::Value| -> u32 {
                        v.as_u64()
                            .map(|n| n as u32)
                            .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
                            .unwrap_or(0)
                    };
                    match fe.exec_type.as_deref() {
                        Some("QUEST_EXEC_UNLOCK_POINT") if fe.param.len() >= 2 => {
                            effects.push(QuestFinishEffect::UnlockPoint(
                                as_u32(&fe.param[0]),
                                as_u32(&fe.param[1]),
                            ));
                        }
                        Some("QUEST_EXEC_UNLOCK_AREA") if fe.param.len() >= 2 => {
                            effects.push(QuestFinishEffect::UnlockArea(
                                as_u32(&fe.param[0]),
                                as_u32(&fe.param[1]),
                            ));
                        }
                        Some("QUEST_EXEC_CHANGE_AVATAR_ELEMET") => {
                            effects.push(QuestFinishEffect::GrantAnemoElement);
                        }
                        Some("QUEST_EXEC_SET_OPEN_STATE") if fe.param.len() >= 2 => {
                            effects.push(QuestFinishEffect::SetOpenState(
                                as_u32(&fe.param[0]),
                                as_u32(&fe.param[1]),
                            ));
                        }
                        Some("QUEST_EXEC_REFRESH_GROUP_SUITE") if fe.param.len() >= 2 => {
                            let scene = as_u32(&fe.param[0]);
                            if let Some((g, suite)) = fe.param[1]
                                .as_str()
                                .and_then(|txt| txt.split_once(','))
                            {
                                if let (Ok(gid), Ok(sid)) =
                                    (g.trim().parse::<u32>(), suite.trim().parse::<u32>())
                                {
                                    effects.push(QuestFinishEffect::RefreshGroupSuite(
                                        scene, gid, sid,
                                    ));
                                }
                            }
                        }
                        _ => {}
                    }
                }
                if let Some(items) = s.gain_items {
                    for it in items {
                        if it.item_id == 1021 {
                            effects.push(QuestFinishEffect::GrantAvatar(10000021));
                        }
                    }
                }

                let satisfied = vec![false; finish_conds.len()];
                engine.subs.push(RealSubQuest {
                    main_id: main_q.id,
                    sub_id: s.sub_id,
                    order: s.order,
                    accept_cond_subs,
                    finish_conds,
                    satisfied,
                    effects,
                    state: QuestStageStatus::Pending,
                });
            }
        }

        engine.activate_ready_subquests();
        Ok(engine)
    }

    pub fn activate_ready_subquests(&mut self) -> Vec<(u32, u32, QuestStageStatus)> {
        let mut activated = Vec::new();
        loop {
            let completed: HashSet<u32> = self
                .subs
                .iter()
                .filter(|s| s.state == QuestStageStatus::Completed)
                .map(|s| s.sub_id)
                .collect();
            let mut changed_any = false;
            for sub in &mut self.subs {
                if sub.state == QuestStageStatus::Pending
                    && sub
                        .accept_cond_subs
                        .iter()
                        .all(|req| completed.contains(req))
                {
                    sub.state = QuestStageStatus::Active;
                    activated.push((sub.main_id, sub.sub_id, QuestStageStatus::Active));
                    changed_any = true;
                }
            }
            if !changed_any {
                break;
            }
        }
        activated
    }

    pub fn restore_states(&mut self, saved: &HashMap<u32, u8>) {
        for sub in &mut self.subs {
            if let Some(&st) = saved.get(&sub.sub_id) {
                sub.state = match st {
                    3 => QuestStageStatus::Completed,
                    2 => QuestStageStatus::Active,
                    _ => QuestStageStatus::Pending,
                };
            }
        }
        self.activate_ready_subquests();
    }

    pub fn export_states(&self) -> HashMap<u32, u8> {
        self.subs
            .iter()
            .filter(|s| s.state != QuestStageStatus::Pending)
            .map(|s| {
                let code = match s.state {
                    QuestStageStatus::Pending => 1,
                    QuestStageStatus::Active => 2,
                    QuestStageStatus::Completed => 3,
                };
                (s.sub_id, code)
            })
            .collect()
    }

    pub fn on_event(&mut self, ev: &QuestEventInput) -> QuestEngineTickResult {
        let mut res = QuestEngineTickResult::default();
        let mut completed_mains_before: HashSet<u32> = HashSet::new();
        for sub in &self.subs {
            if self
                .subs
                .iter()
                .filter(|s| s.main_id == sub.main_id)
                .all(|s| s.state == QuestStageStatus::Completed)
            {
                completed_mains_before.insert(sub.main_id);
            }
        }

        for sub in &mut self.subs {
            if sub.state != QuestStageStatus::Active {
                continue;
            }
            let mut matched = false;
            for (idx, cond) in sub.finish_conds.iter().enumerate() {
                if sub.satisfied[idx] {
                    continue;
                }
                let hit = match (cond, ev) {
                    (QuestCondRule::FinishPlot(a), QuestEventInput::FinishPlot(b)) => a == b,
                    (QuestCondRule::CompleteTalk(a), QuestEventInput::CompleteTalk(b)) => a == b,
                    (QuestCondRule::TriggerFire(a), QuestEventInput::TriggerFire(b)) => a == b,
                    (
                        QuestCondRule::UnlockTransPoint(s0, p0),
                        QuestEventInput::UnlockTransPoint(s1, p1),
                    ) => s0 == s1 && p0 == p1,
                    (QuestCondRule::SkillUsed(a), QuestEventInput::SkillUsed(b)) => a == b,
                    (QuestCondRule::LuaNotify(a), QuestEventInput::LuaNotify(b)) => a == b,
                    _ => false,
                };
                if hit {
                    sub.satisfied[idx] = true;
                    matched = true;
                }
            }
            if matched && (sub.satisfied.iter().all(|&b| b) || sub.finish_conds.is_empty()) {
                sub.state = QuestStageStatus::Completed;
                res.changed_subs
                    .push((sub.main_id, sub.sub_id, QuestStageStatus::Completed));
                res.effects.extend(sub.effects.clone());
            }
        }

        if !res.changed_subs.is_empty() {
            let newly_active = self.activate_ready_subquests();
            res.changed_subs.extend(newly_active);

            let mut main_ids: Vec<u32> = self.subs.iter().map(|s| s.main_id).collect();
            main_ids.sort_unstable();
            main_ids.dedup();
            for mid in main_ids {
                if !completed_mains_before.contains(&mid)
                    && self
                        .subs
                        .iter()
                        .filter(|s| s.main_id == mid)
                        .all(|s| s.state == QuestStageStatus::Completed)
                {
                    res.completed_main_ids.push(mid);
                }
            }
        }

        res
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spatial_quest_chain_advances_and_parses_markdown() {
        let mut orch = QuestOrchestrator::prologue_act1_default();
        assert_eq!(orch.active_stage().map(|s| s.quest_id), Some(35104));

        // Walking to beach point (2740.35, 194.51, -1720.01) advances 35104 -> 35101
        let done = orch.tick(3, Vec3::new(2740.35, 194.51, -1720.01));
        assert_eq!(done.len(), 1);
        assert_eq!(done[0].quest_id, 35104);
        assert_eq!(orch.active_stage().map(|s| s.quest_id), Some(35101));

        // Parsing a real markdown marker adds an active spatial trigger
        let md = "## [Gatilho] Prologo Ato 1\n- **Posição:** `scene=3` | `x=2740.35, y=194.51, z=-1720.01`\n- **Descrição:** bau aqui\n";
        assert_eq!(orch.load_markdown_markers(md), 1);
        let custom_done = orch.tick(3, Vec3::new(2740.0, 194.5, -1720.0));
        assert!(custom_done.iter().any(|s| s.description == "bau aqui"));
    }

    #[test]
    fn real_quest_engine_advances_in_exact_order() {
        let dir = std::env::temp_dir().join(format!(
            "teyvat_real_quest_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        fs::write(
            dir.join("350.json"),
            r#"{
                "id": 350,
                "subQuests": [
                    {
                        "subId": 35001,
                        "order": 1,
                        "acceptCond": [],
                        "finishCond": [{"type": "QUEST_CONTENT_FINISH_PLOT", "param": [35001]}]
                    }
                ]
            }"#,
        )
        .unwrap();

        fs::write(
            dir.join("351.json"),
            r#"{
                "id": 351,
                "subQuests": [
                    {
                        "subId": 35104,
                        "order": 1,
                        "acceptCond": [{"type": "QUEST_COND_STATE_EQUAL", "param": [35001, 3]}],
                        "finishCond": [{"type": "QUEST_CONTENT_TRIGGER_FIRE", "param": [1001]}]
                    },
                    {
                        "subId": 35106,
                        "order": 2,
                        "acceptCond": [{"type": "QUEST_COND_STATE_EQUAL", "param": [35104, 3]}],
                        "finishCond": [{"type": "QUEST_CONTENT_UNLOCK_TRANS_POINT", "param": [3, 6]}]
                    }
                ]
            }"#,
        )
        .unwrap();

        fs::write(
            dir.join("352.json"),
            r#"{
                "id": 352,
                "subQuests": [
                    {
                        "subId": 35205,
                        "order": 1,
                        "acceptCond": [{"type": "QUEST_COND_STATE_EQUAL", "param": [35106, 3]}],
                        "finishCond": [{"type": "QUEST_CONTENT_FINISH_PLOT", "param": [35205]}],
                        "finishExec": [
                            {"type": "QUEST_EXEC_UNLOCK_POINT", "param": ["3", "7"]},
                            {"type": "QUEST_EXEC_UNLOCK_AREA", "param": ["3", "1"]},
                            {"type": "QUEST_EXEC_CHANGE_AVATAR_ELEMET", "param": ["7", "0"]}
                        ]
                    }
                ]
            }"#,
        )
        .unwrap();

        fs::write(
            dir.join("354.json"),
            r#"{
                "id": 354,
                "subQuests": [
                    {
                        "subId": 35402,
                        "order": 1,
                        "acceptCond": [{"type": "QUEST_COND_STATE_EQUAL", "param": [35205, 3]}],
                        "finishCond": [{"type": "QUEST_CONTENT_COMPLETE_TALK", "param": [35402]}],
                        "gainItems": [{"itemId": 1021}]
                    }
                ]
            }"#,
        )
        .unwrap();

        let mut engine =
            RealQuestEngine::load_from_bin_output_dir(&dir, &[350, 351, 352, 354]).unwrap();
        assert_eq!(engine.subs[0].sub_id, 35001);
        assert_eq!(engine.subs[0].state, QuestStageStatus::Active);

        // Out-of-order event before 35001 finishes must not advance 35106
        let premature = engine.on_event(&QuestEventInput::UnlockTransPoint(3, 6));
        assert!(premature.changed_subs.is_empty());

        // 35001 -> activates 35104
        let r1 = engine.on_event(&QuestEventInput::FinishPlot(35001));
        assert!(r1
            .changed_subs
            .contains(&(350, 35001, QuestStageStatus::Completed)));
        assert!(r1
            .changed_subs
            .contains(&(351, 35104, QuestStageStatus::Active)));

        // 35104 -> activates 35106
        let r2 = engine.on_event(&QuestEventInput::TriggerFire(1001));
        assert!(r2
            .changed_subs
            .contains(&(351, 35106, QuestStageStatus::Active)));

        // 35106 -> activates 35205
        let r3 = engine.on_event(&QuestEventInput::UnlockTransPoint(3, 6));
        assert!(r3
            .changed_subs
            .contains(&(352, 35205, QuestStageStatus::Active)));

        // 35205 -> unlocks Statue point [3,7], area [3,1], grants Anemo, activates 35402
        let r4 = engine.on_event(&QuestEventInput::FinishPlot(35205));
        assert!(r4.effects.contains(&QuestFinishEffect::UnlockPoint(3, 7)));
        assert!(r4.effects.contains(&QuestFinishEffect::UnlockArea(3, 1)));
        assert!(r4.effects.contains(&QuestFinishEffect::GrantAnemoElement));
        assert!(r4
            .changed_subs
            .contains(&(354, 35402, QuestStageStatus::Active)));

        // 35402 -> grants Amber (10000021)
        let r5 = engine.on_event(&QuestEventInput::CompleteTalk(35402));
        assert!(r5
            .effects
            .contains(&QuestFinishEffect::GrantAvatar(10000021)));
        assert!(r5.completed_main_ids.contains(&354));

        let _ = fs::remove_dir_all(&dir);
    }
}
