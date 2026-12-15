//! コミット済みのコーパス（`verification/quint/traces/`）を読む。Quint は要らない。

use std::path::{Path, PathBuf};

use crate::action_decoder::ActionDecoder;
use crate::itf_state::ItfState;
use crate::itf_trace::ItfTrace;
use crate::quint_state::QuintState;
use crate::step_args::StepArgs;
use crate::trace_replay::PlannedStep;

/// 1 本のトレース（名前・ステップ・状態）。
pub struct Corpus {
  /// トレース名。
  pub name: String,
  /// ステップ。
  pub steps: Vec<PlannedStep>,
  /// 状態（`.fail()` の次状態は `None`）。
  pub states: Vec<Option<QuintState>>,
}

fn traces_dir() -> PathBuf {
  Path::new(env!("CARGO_MANIFEST_DIR")).join("../../verification/quint/traces")
}

fn sorted_files(dir: &Path, suffix: &str) -> Result<Vec<PathBuf>, String> {
  let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
    .map_err(|error| format!("{}: {error}", dir.display()))?
    .filter_map(|entry| entry.ok().map(|e| e.path()))
    .filter(|path| path.to_string_lossy().ends_with(suffix))
    .collect();
  out.sort();
  Ok(out)
}

fn states_of(trace: &ItfTrace) -> Result<Vec<Option<QuintState>>, String> {
  trace.states.iter().map(QuintState::from_itf).collect()
}

impl Corpus {
  /// 主コーパス（`quint test` の 54 本と静的ステップ表）。
  pub fn main() -> Result<Vec<Self>, String> {
    let dir = traces_dir().join("main");
    sorted_files(&dir, ".itf.json")?
      .into_iter()
      .map(|path| {
        let name = path.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(".itf.json")).ok_or("name")?;
        let table = StepArgs::load_table(&dir.join(format!("{name}.steps.json")))?;
        let trace = ItfTrace::load(&path)?;
        let steps = table.into_iter().map(|step| (step.call, step.expect_fail)).collect();
        Ok(Self { name: name.to_string(), steps, states: states_of(&trace)? })
      })
      .collect()
  }

  /// 副コーパス（`quint run --mbt` の固定シード）。
  pub fn random() -> Result<Vec<Self>, String> {
    let dir = traces_dir().join("random").join("seed-2a");
    sorted_files(&dir, ".itf.json")?.into_iter().map(|path| Self::decode_random(&path)).collect()
  }

  /// 観測モードのコーパス（`verification/quint/traces_observe/`、`quint run --mbt` のシナリオを絞った step）。
  pub fn observe() -> Result<Vec<Self>, String> {
    let dir = traces_dir().with_file_name("traces_observe");
    sorted_files(&dir, ".itf.json")?.into_iter().map(|path| Self::decode_random(&path)).collect()
  }

  fn decode_random(path: &Path) -> Result<Self, String> {
    let name = path.file_name().and_then(|n| n.to_str()).ok_or("name")?.to_string();
    let trace = ItfTrace::load(path)?;
    let states = states_of(&trace)?;
    let mut steps = Vec::new();
    for (index, raw) in trace.states.iter().enumerate().skip(1) {
      let ItfState::Enabled { action: Some(action), picks: Some(picks), .. } = raw else {
        return Err(format!("{name}#{index}: random state without actionTaken/nondetPicks"));
      };
      let (Some(pre), Some(post)) = (&states[index - 1], &states[index]) else {
        return Err(format!("{name}#{index}: disabled state in the random corpus"));
      };
      let call = ActionDecoder::new(picks, pre, post)?.decode(action).map_err(|e| format!("{name}#{index}: {e}"))?;
      steps.push((call, false));
    }
    Ok(Self { name, steps, states })
  }
}
