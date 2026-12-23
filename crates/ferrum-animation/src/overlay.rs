//! LIFO model-script overlay stack with optional expiration timers, weapon-prefix fallback,
//! `aniAlias` resolution, and `T_<A>_2_<B>` auto-transition lookup.

use bevy_asset::{Assets, Handle};
use compact_str::CompactString;
use ferrum_assets::{AnimBlendDescriptor, AnimDescriptor, ModelScriptAsset};
use smallvec::SmallVec;

/// Active animation overlay pushed on top of an actor's base [`ModelScriptAsset`].
#[derive(Clone, Debug)]
pub struct ActiveOverlay {
    pub name: CompactString,
    pub script: Handle<ModelScriptAsset>,
    pub remaining_ms: Option<u32>,
}

/// Result of resolving an animation name through [`OverlayStack`].
#[derive(Clone, Debug)]
pub struct ResolvedAnim<'a> {
    /// Name of the owning script/overlay (empty for base script).
    pub source_overlay: CompactString,
    /// Descriptor of the requested animation or alias (carries `layer`, `next`, `blend_in/out`, `reverse`).
    pub descriptor: &'a AnimDescriptor,
    /// Underlying animation name to load `.MAN` samples from (follows `aniAlias` chains).
    pub clip_name: CompactString,
    /// Descriptor carrying the underlying frame events (either `descriptor` or alias target).
    pub events_descriptor: &'a AnimDescriptor,
    /// `aniBlend` transition metadata when the requested name resolved through a blend node.
    pub blend: Option<&'a AnimBlendDescriptor>,
    /// Asset handle owning [`Self::events_descriptor`] (may be an alias target in another script).
    pub events_script: Handle<ModelScriptAsset>,
}

/// LIFO stack resolving animation names top-to-bottom before falling back to base script.
#[derive(Clone, Debug, Default)]
pub struct OverlayStack {
    pub base: Option<Handle<ModelScriptAsset>>,
    pub overlays: SmallVec<[ActiveOverlay; 4]>,
    /// Incremented whenever base/overlay membership changes so resolvers can cache safely.
    pub revision: u64,
}

impl OverlayStack {
    /// Pushes an overlay onto the top of the LIFO stack.
    pub fn push(&mut self, overlay: ActiveOverlay) {
        self.overlays.push(overlay);
        self.revision = self.revision.wrapping_add(1);
    }

    /// Replaces the base model script and invalidates cached resolution.
    pub fn set_base(&mut self, base: Option<Handle<ModelScriptAsset>>) {
        if self.base != base {
            self.base = base;
            self.revision = self.revision.wrapping_add(1);
        }
    }

    /// Appends overlays and invalidates cached resolution when non-empty.
    pub fn extend_overlays(&mut self, overlays: impl IntoIterator<Item = ActiveOverlay>) {
        let before = self.overlays.len();
        self.overlays.extend(overlays);
        if self.overlays.len() != before {
            self.revision = self.revision.wrapping_add(1);
        }
    }

    /// Monotonic cache revision for resolution caches.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Removes the topmost matching overlay by name. Returns `true` if removed.
    pub fn remove_by_name(&mut self, name: &str) -> bool {
        if let Some(pos) = self
            .overlays
            .iter()
            .rposition(|ov| ov.name.eq_ignore_ascii_case(name))
        {
            self.overlays.remove(pos);
            self.revision = self.revision.wrapping_add(1);
            true
        } else {
            false
        }
    }

    /// Decrements timed overlays by `dt_ms` and evicts expired entries.
    pub fn tick_timers(&mut self, dt_ms: u32) {
        let before = self.overlays.len();
        self.overlays.retain_mut(|ov| match &mut ov.remaining_ms {
            Some(rem) => {
                *rem = rem.saturating_sub(dt_ms);
                *rem > 0
            }
            None => true,
        });
        if self.overlays.len() != before {
            self.revision = self.revision.wrapping_add(1);
        }
    }

    /// Resolves `name` top-to-bottom across overlays then base, with optional weapon-prefix
    /// fallback (e.g. `weapon_prefix = Some("1H")` tries `S_1HRUNL` before `S_RUNL`) and
    /// `aniAlias` chain resolution.
    pub fn resolve<'a>(
        &self,
        scripts: &'a Assets<ModelScriptAsset>,
        name: &str,
        weapon_prefix: Option<&str>,
    ) -> Option<ResolvedAnim<'a>> {
        if let Some(prefix) = weapon_prefix
            && !prefix.is_empty()
            && let Some(prefixed) = insert_weapon_prefix(name, prefix)
            && let Some(found) = self.resolve_exact(scripts, &prefixed)
        {
            return Some(found);
        }
        self.resolve_exact(scripts, name)
    }

    /// Resolves an exact animation name LIFO top-to-bottom, respecting `aniDisable` and `aniAlias`.
    pub fn resolve_exact<'a>(
        &self,
        scripts: &'a Assets<ModelScriptAsset>,
        name: &str,
    ) -> Option<ResolvedAnim<'a>> {
        self.resolve_exact_depth(scripts, name, 0)
    }

    fn resolve_exact_depth<'a>(
        &self,
        scripts: &'a Assets<ModelScriptAsset>,
        name: &str,
        depth: u32,
    ) -> Option<ResolvedAnim<'a>> {
        if depth > 8 {
            return None;
        }
        // Overlays top-to-bottom, then base script. A blend node may target an animation
        // defined in a lower overlay or the base script, so resolve `blend.next` through
        // the whole stack rather than only the script that owns the blend.
        for ov in self.overlays.iter().rev() {
            let Some(script) = scripts.get(&ov.script) else {
                continue;
            };
            if script.is_disabled(name) {
                return None;
            }
            if let Some(desc) = script.find_anim(name) {
                return Some(self.finish_resolved(
                    scripts,
                    &ov.name,
                    ov.script.clone(),
                    desc,
                    None,
                ));
            }
            if let Some(blend) = script.find_blend(name)
                && !blend.next.is_empty()
                && let Some(target) = self.resolve_exact_depth(scripts, &blend.next, depth + 1)
            {
                return Some(ResolvedAnim {
                    source_overlay: ov.name.clone(),
                    descriptor: target.descriptor,
                    clip_name: target.clip_name,
                    events_descriptor: target.events_descriptor,
                    events_script: target.events_script,
                    blend: Some(blend),
                });
            }
        }
        let base_handle = self.base.as_ref()?;
        let base = scripts.get(base_handle)?;
        if base.is_disabled(name) {
            return None;
        }
        if let Some(desc) = base.find_anim(name) {
            return Some(self.finish_resolved(
                scripts,
                &CompactString::default(),
                base_handle.clone(),
                desc,
                None,
            ));
        }
        if let Some(blend) = base.find_blend(name)
            && !blend.next.is_empty()
            && let Some(target) = self.resolve_exact_depth(scripts, &blend.next, depth + 1)
        {
            return Some(ResolvedAnim {
                source_overlay: CompactString::default(),
                descriptor: target.descriptor,
                clip_name: target.clip_name,
                events_descriptor: target.events_descriptor,
                events_script: target.events_script,
                blend: Some(blend),
            });
        }
        None
    }

    fn finish_resolved<'a>(
        &self,
        scripts: &'a Assets<ModelScriptAsset>,
        source_overlay: &CompactString,
        source_handle: Handle<ModelScriptAsset>,
        descriptor: &'a AnimDescriptor,
        blend: Option<&'a AnimBlendDescriptor>,
    ) -> ResolvedAnim<'a> {
        let mut target_desc = descriptor;
        let mut events_script = source_handle;
        let mut clip_name = descriptor.name.clone();
        let mut target_blend = blend;
        for _ in 0..8 {
            let Some(alias_target) = target_desc.alias_of.as_deref() else {
                break;
            };
            clip_name = CompactString::from(alias_target);
            if let Some((next_script, next_desc, next_blend)) =
                self.find_descriptor_raw(scripts, alias_target)
            {
                target_desc = next_desc;
                target_blend = next_blend;
                events_script = next_script;
                clip_name.clone_from(&target_desc.name);
            } else {
                break;
            }
        }
        ResolvedAnim {
            source_overlay: source_overlay.clone(),
            descriptor,
            clip_name,
            events_descriptor: target_desc,
            events_script,
            blend: target_blend,
        }
    }

    /// Searches for an automatic transition sequence when replacing `S_<OLD>` with `S_<NEW>`:
    /// 1. `T_<OLD>_2_<NEW>`
    /// 2. `T_STAND_2_<NEW>` (if leaving `Stand`)
    /// 3. `T_<OLD>_2_STAND` (if entering `Stand`)
    pub fn find_auto_transition(
        &self,
        scripts: &Assets<ModelScriptAsset>,
        from_anim: &str,
        to_anim: &str,
        weapon_prefix: Option<&str>,
    ) -> Option<CompactString> {
        let from_state = strip_state_prefix(from_anim)?;
        let to_state = strip_state_prefix(to_anim)?;
        if from_state.eq_ignore_ascii_case(to_state) {
            return None;
        }

        let direct = format!("T_{from_state}_2_{to_state}");
        if self.resolve(scripts, &direct, weapon_prefix).is_some() {
            return Some(CompactString::from(direct));
        }

        if from_state.eq_ignore_ascii_case("STAND") {
            let from_stand = format!("T_STAND_2_{to_state}");
            if self.resolve(scripts, &from_stand, weapon_prefix).is_some() {
                return Some(CompactString::from(from_stand));
            }
        }

        if to_state.eq_ignore_ascii_case("STAND") {
            let to_stand = format!("T_{from_state}_2_STAND");
            if self.resolve(scripts, &to_stand, weapon_prefix).is_some() {
                return Some(CompactString::from(to_stand));
            }
        }

        None
    }

    fn find_descriptor_raw<'a>(
        &self,
        scripts: &'a Assets<ModelScriptAsset>,
        name: &str,
    ) -> Option<(
        Handle<ModelScriptAsset>,
        &'a AnimDescriptor,
        Option<&'a AnimBlendDescriptor>,
    )> {
        for ov in self.overlays.iter().rev() {
            if let Some(script) = scripts.get(&ov.script)
                && let Some((desc, blend)) = resolve_script_entry(script, name, 0)
            {
                return Some((ov.script.clone(), desc, blend));
            }
        }
        let handle = self.base.as_ref()?;
        let (desc, blend) = resolve_script_entry(scripts.get(handle)?, name, 0)?;
        Some((handle.clone(), desc, blend))
    }
}

/// Resolves an animation name through `aniBlend` transitions before looking for an
/// actual clip descriptor (e.g. `T_JUMPUP_2_HANG` -> `S_HANG` with blend timings).
fn resolve_script_entry<'a>(
    script: &'a ModelScriptAsset,
    name: &str,
    depth: u32,
) -> Option<(&'a AnimDescriptor, Option<&'a AnimBlendDescriptor>)> {
    if depth > 4 {
        return None;
    }
    if let Some(desc) = script.find_anim(name) {
        return Some((desc, None));
    }
    let blend = script.find_blend(name)?;
    if blend.next.is_empty() {
        return None;
    }
    let (desc, _) = resolve_script_entry(script, &blend.next, depth + 1)?;
    Some((desc, Some(blend)))
}

fn strip_state_prefix(name: &str) -> Option<&str> {
    let bytes = name.as_bytes();
    if bytes.len() >= 3 && bytes[0].eq_ignore_ascii_case(&b'S') && bytes[1] == b'_' {
        Some(&name[2..])
    } else {
        None
    }
}

fn insert_weapon_prefix(name: &str, prefix: &str) -> Option<CompactString> {
    let underscore = name.find('_')?;
    let head = &name[..=underscore];
    let tail = &name[underscore + 1..];
    if tail.len() >= prefix.len() && tail[..prefix.len()].eq_ignore_ascii_case(prefix) {
        return None;
    }
    Some(CompactString::from(format!("{head}{prefix}{tail}")))
}
