import i18n from "../i18n";

const keys = [
  "acting_asr_unavailable", "acting_asr_failed", "acting_vad_unavailable", "acting_vad_failed",
  "acting_qc_failed", "acting_qc_normalization_failed", "acting_voice_check_failed",
  "acting_wespeaker_unavailable", "acting_similarity_reference_required",
  "acting_alignment_failed", "acting_store_failed",
] as const;

export function actingError(code: string | undefined): string | undefined {
  const key = keys.find(key => key === code);
  return key && i18n.t(`actingErrors.${key}`);
}
