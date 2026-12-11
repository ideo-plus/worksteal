//! 秘密値とフェイクが、漏洩や記録の二重化につながるトレイトを実装していないことをコンパイル時に確かめる。
//!
//! 対象が禁止トレイトのどれかを実装していると `check` の候補が 2 つになり、型推論が曖昧になってコンパイルできない。

use worksteal_runtime::{
  FakeClock, FakeGitHub, FakeGitWorktree, FakeHostBudget, FakeNotifier, FakeOrca, ProcessSpec, SecretValue,
};

trait LacksLeakTraits<Marker> {
  fn check() {}
}

impl<T: ?Sized> LacksLeakTraits<()> for T {}

struct ViaDebug;
struct ViaDisplay;
struct ViaClone;
struct ViaSerialize;

impl<T: ?Sized + std::fmt::Debug> LacksLeakTraits<ViaDebug> for T {}
impl<T: ?Sized + std::fmt::Display> LacksLeakTraits<ViaDisplay> for T {}
impl<T: Clone> LacksLeakTraits<ViaClone> for T {}
impl<T: ?Sized + serde::Serialize> LacksLeakTraits<ViaSerialize> for T {}

trait LacksClone<Marker> {
  fn check() {}
}

impl<T: ?Sized> LacksClone<()> for T {}
impl<T: Clone> LacksClone<ViaClone> for T {}

#[test]
fn secret_value_cannot_be_printed_serialized_or_cloned() {
  <SecretValue as LacksLeakTraits<_>>::check();
  <ProcessSpec as LacksLeakTraits<_>>::check();
}

#[test]
fn fakes_cannot_be_cloned() {
  <FakeClock as LacksClone<_>>::check();
  <FakeGitHub as LacksClone<_>>::check();
  <FakeOrca as LacksClone<_>>::check();
  <FakeGitWorktree as LacksClone<_>>::check();
  <FakeHostBudget as LacksClone<_>>::check();
  <FakeNotifier as LacksClone<_>>::check();
}
