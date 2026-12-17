use super::*;

/// Controls never enter through a client recipe. They are a projection of
/// one frozen style plan with the style channels removed, *not* a second
/// call to preview (which could rotate the clip or choose a new source).
pub(super) fn attach(
    d: &mut Prepared,
    projection: &Projection,
    base_params: tts_host::Params,
    input: impl Fn(&tts_host::Params, &str, &Option<String>) -> Result<String, String>,
) -> Result<(), String> {
    if d.variant != "pair" {
        return Ok(());
    }
    let mut control = d.clone();
    control.text = projection.engine.clone();
    control.params = base_params;
    if d.plan
        .provenance
        .get("axis:direction")
        .is_some_and(|x| x == "native")
    {
        control.instruction = None;
    }
    control.input_key = input(&control.params, &control.text, &control.instruction)?;
    let mode = if control.input_key != d.input_key {
        "matched"
    } else if d
        .plan
        .provenance
        .iter()
        .any(|(k, v)| k.starts_with("axis:") && v == "rank_only")
    {
        // Keep the explicit style seed, vary only the neutral arm.
        control.params.seed = (d.params.seed + 1) % tts_host::SEED_RANGE;
        control.input_key = input(&control.params, &control.text, &control.instruction)?;
        "rank_only"
    } else {
        "reused"
    };
    let identity = key(&(
        &d.plan.id,
        &d.input_key,
        &control.input_key,
        &d.plan.snapshot,
        2,
    ))?;
    let id = if mode == "reused" {
        d.plan.id.clone()
    } else {
        sp::new_id()
    };
    for (arm, plan) in [("style", &mut d.plan), ("neutral", &mut control.plan)] {
        let p = &mut plan.provenance;
        if mode == "matched" {
            p.insert("style_pair_control".into(), identity.clone());
        }
        p.insert("style_pair_mode".into(), mode.into());
        p.insert("style_pair_budget".into(), "2".into());
        p.insert("style_pair_arm".into(), arm.into());
        p.insert(
            "style_pair_neutral_seed".into(),
            control.params.seed.to_string(),
        );
        p.insert("style_pair_neutral_plan".into(), id.clone());
    }
    if mode == "reused" {
        return Ok(());
    }
    control.number = d.number.checked_add(1).ok_or_else(unsupported)?;
    let plan = &mut control.plan;
    plan.id = id;
    plan.range_map = projection.map.clone();
    plan.commands.clear();
    if let Some(author) = &control.instruction {
        plan.commands.push(format!("instruction:{author}"));
    }
    plan.targets.clear();
    plan.sample = None;
    plan.snapshot.transition.style_source = None;
    plan.losses
        .retain(|s| s.starts_with("synthesis:") || s.starts_with("author_direction:"));
    plan.provenance.retain(|k, _| {
        !k.starts_with("axis:")
            && !k.starts_with("origin:")
            && !matches!(
                k.as_str(),
                "style_rev" | "sample_hash" | "intensity" | "mood"
            )
    });
    control.target_key = key(&(
        "neutral",
        &plan.snapshot.language_plan,
        &plan.snapshot.selected,
        &plan.snapshot.voice_fingerprint,
        "k7-v1",
    ))?;
    plan.provenance
        .insert("input_key".into(), control.input_key.clone());
    plan.provenance
        .insert("target_key".into(), control.target_key.clone());
    plan.provenance.insert(
        "params".into(),
        serde_json::to_string(&control.params).map_err(|_| unsupported())?,
    );
    plan.provenance
        .insert("seed".into(), control.params.seed.to_string());
    plan.check(None).map_err(|_| unsupported())?;
    d.neutral = Some(Box::new(control));
    Ok(())
}
