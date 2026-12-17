import type { VoiceEntry } from "../api";
import type { EngineCaps } from "../speech";
import i18n from "../i18n";

export type ReferenceMode = "auto" | "in_context" | "x_vector_only";
export type ReferenceReview =
  | { reference_mode: "in_context"; reference_review: {audioRevision:string;transcriptDigest:string;consent:true} }
  | { reference_mode: "x_vector_only"; reference_review: {audioRevision:string;consent:true} };
export type ReferenceCard = { voice:VoiceEntry; revision:string; transcript:string };

const supported = new Set(["ru","en","zh","ja","ko","de","fr","es","pt","it"]);

export function reviewedReferenceCard(voice: VoiceEntry | undefined, caps: EngineCaps | undefined): ReferenceCard | undefined {
  if (!caps || (caps.id !== "qwen3-tts" && caps.id !== "qwen3-tts-ru") || caps.unavailable ||
      caps.clone === "none" || !voice || caps.presets.some(p => p.id === voice.name) ||
      !voice.audio_revision || voice.audio_revision.length > 128 || voice.audio.toLowerCase() !== "wav" ||
      voice.card.kind !== "clone" || voice.card.rotate || !["own","permitted","public"].includes(voice.card.consent)) return;
  const tag = voice.card.lang;
  if (!supported.has(tag.split("-")[0]) || !/^[a-z]{2}(?:-[a-zA-Z0-9]{2,8})*$/u.test(tag)) return;
  try { new Intl.Locale(tag); } catch { return; }
  // Match Rust str::trim without silently normalizing the reviewed transcript.
  const transcript = voice.card.transcript_auto ? "" : (voice.transcript ?? "").replace(/^\p{White_Space}+|\p{White_Space}+$/gu, "");
  return {voice, revision:voice.audio_revision, transcript};
}

export async function makeReferenceReview(mode: Exclude<ReferenceMode,"auto">, card: ReferenceCard): Promise<ReferenceReview> {
  const audioRevision = card.revision;
  if (mode === "x_vector_only") return {reference_mode:mode,reference_review:{audioRevision,consent:true}};
  if (!card.transcript) throw new Error(i18n.t("voices.transcriptNone"));
  const bytes = await crypto.subtle.digest("SHA-256",new TextEncoder().encode(card.transcript));
  const transcriptDigest = [...new Uint8Array(bytes)].map(b => b.toString(16).padStart(2,"0")).join("");
  return {reference_mode:mode,reference_review:{audioRevision,transcriptDigest,consent:true}};
}
