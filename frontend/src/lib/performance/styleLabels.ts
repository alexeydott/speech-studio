import type { TFunction } from "i18next";

const axes = {
  pace_ratio: "styleEditor.axisPace", tempo: "styleEditor.axisPace", pace: "styleEditor.axisPace", rate: "styleEditor.axisPace",
  rhythm_full_pace_ratio: "actingStyleMeasure.fullPace",
  rhythm_word_quiet_fraction: "actingStyleMeasure.between_words",
  rhythm_clause_quiet_fraction: "actingStyleMeasure.clause",
  rhythm_sentence_quiet_fraction: "actingStyleMeasure.sentence",
  rhythm_word_pause_ratio: "actingStyleMeasure.wordRatio",
  rhythm_clause_pause_ratio: "actingStyleMeasure.clauseRatio",
  rhythm_sentence_pause_ratio: "actingStyleMeasure.sentenceRatio",
  contrast_db: "styleEditor.axisContrast",
  span_st: "styleEditor.axisPitch",
  final_st_per_s: "styleEditor.axisEnding",
  pause_share: "styleEditor.pause", pause: "styleEditor.pause",
  focus: "styleEditor.focus",
  direction: "styleEditor.intent", author_direction: "styleEditor.intent",
  continuation: "styleEditor.continuation",
  synthesis: "styleEditor.axisSynthesis",
} as const;

const reasons = {
  manual_assignment: "styleEditor.settingsOnly",
  manual_conflict: "styleEditor.authorLimit", author_constraint: "styleEditor.authorLimit",
  stale_source: "speech.deliveryChanged", changed_neighbor: "speech.deliveryChanged", missing_live_link: "speech.deliveryChanged",
  missing_source: "styleEditor.sourceRequired", missing_voice: "styleEditor.sourceRequired",
  missing_model: "styleEditor.modelRequired", unavailable_handler: "styleEditor.modelRequired",
  missing_style: "styleEditor.profileRequired", missing_profile: "styleEditor.profileRequired",
  missing_consent: "styleEditor.consentRequired", missing_text: "styleEditor.referenceTextRequired",
  reference_review_required: "actingReference.open", missing_translation: "styleEditor.translationRequired",
  wrong_language: "actingLine.wrongLanguage", ambiguous_language: "styleEditor.languageRequired",
  ambiguous_range: "styleEditor.selection",
  protected_block: "styleEditor.protected",
  unsupported_mode: "styleEditor.unsupported", unsupported_direction: "styleEditor.unsupported",
  unsupported_tag: "styleEditor.unsupported", no_weak_tag: "styleEditor.unsupported", incompatible_recipe: "styleEditor.unsupported",
  unsupported_block_mood: "styleEditor.unsupported", unsupported_character_controls: "styleEditor.unsupported",
  unsupported_addressee: "styleEditor.sceneAddresseeHint",
  role_mood_used_by_scene: "styleEditor.roleMoodUsedByScene",
  reference_duration_out_of_range: "styleEditor.referenceDurationOutOfRange",
  invalid_style_controls: "styleEditor.invalidStyle", invalid_style_axes: "styleEditor.invalidStyle",
  unexpected_style: "styleEditor.invalidStyle", missing_character: "styleEditor.invalidStyle",
  project_sample_requires_block: "styleEditor.blockSampleOnly",
  own_ref_overridden: "styleEditor.masked",
  unlink_match_previous: "styleEditor.unlink",
  failed_qc: "styleEditor.checkRequired", unverified_trial: "styleEditor.checkRequired",
  unmeasured_boundary: "styleEditor.unmeasuredPause", unconfirmed_feature: "styleEditor.checkRequired",
  no_gradation: "styleEditor.noGradation", no_direct_control: "styleEditor.rankOnly",
  style_rhythm_unverified: "actingStyleMeasure.rhythmUnverified",
  no_verified_rhythm_control: "actingStyleMeasure.noVerifiedControl",
  manual_review_required: "actingStyleMeasure.manualReviewRequired",
  pace_requires_language_calibration: "actingStyleMeasure.needsLanguageCalibration",
  rank_only: "styleEditor.rankOnly",
} as const;

const own = <T extends object>(map: T, key: string): T[keyof T] | undefined =>
  Object.hasOwn(map, key) ? map[key as keyof T] : undefined;

export function styleAxis(t: TFunction, raw: string): string {
  return t(own(axes, raw.split(":")[0]) ?? "styleEditor.unknownAxis");
}

export function styleDetail(t: TFunction, raw: string, knownBlocks: readonly string[] = []): string {
  if (knownBlocks.includes(raw)) return t("styleEditor.protectedNamed", { block: raw });
  const separator = raw.indexOf(":");
  if (separator > 0) {
    const axis = raw.slice(0, separator), value = raw.slice(separator + 1);
    if (axis === "instruction") return t("styleEditor.instructionDetail", { value });
    if (axis === "native_speed" && Number.isFinite(Number(value)) && Number(value) > 0) {
      return t("styleEditor.speedDetail", { value: Math.round(Number(value) * 100) });
    }
    if (axis === "markup") return t("styleEditor.engineCue");
    const reason = value.slice(value.lastIndexOf(":") + 1);
    return t("styleEditor.axisLimitation", { axis: styleAxis(t, axis), reason: t(own(reasons, reason) ?? "styleEditor.unknownDetail") });
  }
  return t(own(reasons, raw) ?? "styleEditor.unknownDetail");
}

export function styleError(t: TFunction, message: string): string {
  return own(reasons, message) || /^[a-z][a-z0-9_]*(?::[a-z0-9_]+)?$/u.test(message)
    ? styleDetail(t, message) : message;
}
