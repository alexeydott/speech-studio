//! Optional, one-boundary audition on the target character's own reading.
//! Does not reuse the same-line receipt, edit speech samples or relax ordinary QC.
use super::*;
use crate::performance::alignment::{Projection, line as align};
use crate::speech::acting::raw_take;
use std::{ops::Range, sync::Arc};

pub(in crate::speech) const FORMAT: &str = "target-quiet-v1";
const MAX_INSERT_MS: u32 = 600;
const MIN_DELTA_MS: u32 = 30;
const MAX_AUDIO_SECONDS: usize = 30;

#[derive(Debug,serde::Serialize,serde::Deserialize)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
pub(in crate::speech) struct MeasuredQuiet{
    format:String, status:String, after:u32, baseline_quiet_ms:u32, requested_quiet_ms:u32,
    dry_quiet_ms:u32, inserted_frames:u32, final_quiet_ms:u32, sample_rate:u32,
}

pub(in crate::speech) struct VerifiedQuiet {
    pub result:MeasuredQuiet,
    pub words:Vec<(String,f64,f64)>,
    digest:String,
}
impl VerifiedQuiet {
    pub(in crate::speech) fn decode(&self,path:&Path,t:&Take)->Result<Vec<f32>,String>{
        let mut whole=t.clone();whole.cut=None;
        let (pcm,rate)=raw_take::staged_mono_flac(path,&whole,&self.digest,&crate::jobs::cancelled)?;
        if rate!=SR{return Err(stale());} self.confirm(path)?;Ok(pcm)
    }
    pub(in crate::speech) fn confirm(&self,path:&Path)->Result<(),String>{
        if source::hash(path)?!=self.digest {return Err(stale());} Ok(())
    }
}

/// No saved request or foreign metadata can change the default trimming policy.
/// A completed, witnessed take is also heard intact during a blind audition.
pub(in crate::speech) fn verified_output(project:&SpeechProject,b:&Block,t:&Take,src:&Path,audition:bool)->Result<Option<VerifiedQuiet>,String>{
    // This is on the hot path for every block of an ordinary book. Do not
    // even traverse the acting history for synth, own or imported recordings.
    if !matches!(t.source.as_str(),"acting_candidate"|"acting")
        || (t.source=="acting_candidate" && !audition) {return Ok(None);}
    let Some((plan,meta))=ctx::frozen_with_meta(project,&b.id,t.n) else{return Ok(None)};
    if plan.route!=Route::TtsStyle {return Ok(None);}
    let Some(json)=plan.provenance.get("style_quiet_result") else{return Ok(None)};
    // A package never imports a local acceptance witness. Its media-only
    // receipt is checked separately at playback, never shown as local evidence.
    if src.parent().and_then(Path::parent).and_then(Path::file_name).and_then(|n|n.to_str())
        !=Some(plan.snapshot.project_id.as_str()) {return Ok(None);}
    let words=attestation::output_witness(src,plan,meta,t)?;
    let r:MeasuredQuiet=serde_json::from_str(json).map_err(|_|stale())?;
    if r.format!=FORMAT || r.status!="applied" || r.sample_rate!=SR || r.inserted_frames==0
        || r.inserted_frames>SR*MAX_INSERT_MS/1000 || !eligible_extension(r.baseline_quiet_ms,r.requested_quiet_ms)
        || r.dry_quiet_ms>=r.final_quiet_ms || r.final_quiet_ms.abs_diff(r.requested_quiet_ms)>20
        || t.voice!=plan.voice_id || plan.engine!="supertonic" || words.is_empty()
        || !t.inserted_silence_inner.is_some_and(|s|(s-f64::from(r.inserted_frames)/f64::from(SR)).abs()<1.0e-6)
        || plan.provenance.get("style_quiet_request").map(String::as_str)!=Some(FORMAT)
    {return Err(stale());}
    let verified=VerifiedQuiet{result:r,words,digest:plan.provenance.get("output_sha256").ok_or_else(stale)?.clone()};
    verified.confirm(src)?; Ok(Some(verified))
}

fn uncertain() -> String {
    fail(Status::Inapplicable, Reason::AmbiguousRange)
}
fn ms(frames: usize, rate: u32) -> u32 {
    (frames as f64 * 1000. / f64::from(rate)).round() as u32
}
pub(in crate::speech) fn eligible_extension(base: u32, target: u32) -> bool {
    (100..=2000).contains(&base)
        && (100..=2000).contains(&target)
        && (MIN_DELTA_MS..=MAX_INSERT_MS).contains(&target.saturating_sub(base))
}

pub(in crate::speech) fn eligible_frames(frames:usize,rate:u32,target_ms:u32) -> bool {
    if !(8000..=96000).contains(&rate) || frames>rate as usize*2 || !(100..=2000).contains(&target_ms) { return false; }
    let rate=u64::from(rate);
    let base=frames as u64*1000;
    let delta=(u64::from(target_ms)*rate).saturating_sub(base);
    base>=100*rate && (u64::from(MIN_DELTA_MS)*rate..=u64::from(MAX_INSERT_MS)*rate).contains(&delta)
}

pub(in crate::speech) fn isolated_words(alignment:&align::Comparison,after:u32)->Option<[[f64;2];2]> {
    let mut pairs=alignment.changes.windows(2).filter(|pair|pair[0].source.is_some_and(|s|s[1]==after));
    let p=pairs.next()?;
    if pairs.next().is_some() {return None;}
    let l=p[0].word?; let r=p[1].word?;
    if [l,r].iter().any(|i|alignment.changes.iter().filter(|u|u.word==Some(*i)).take(2).count()!=1) {return None;}
    alignment.observe_punctuation_words(after)
}

pub(in crate::speech) fn pure_gap(
    samples: &[f32],
    rate: u32,
    neighbors: [[f64; 2]; 2],
) -> Option<Range<usize>> {
    if !(8000..=96000).contains(&rate) || samples.len() > rate as usize * MAX_AUDIO_SECONDS {
        return None;
    }
    let [[a, b], [c, z]] = neighbors;
    let ordered = 0. <= a && a < b && b < c && c < z;
    let in_bounds = z <= samples.len() as f64 / f64::from(rate);
    if !(ordered && in_bounds && [a, b, c, z].into_iter().all(f64::is_finite)) {
        return None;
    }
    let at = |t: f64| (t * f64::from(rate)).round() as usize;
    let gap = at(b)..at(c);
    let len = gap.len();
    if len < (rate as usize * 60).div_ceil(1000) || len > rate as usize * 2 {
        return None;
    }
    let slice=(rate as usize/100).max(1);
    let audible = |word: &[f32]| word.chunks_exact(slice).filter(|s| {
        s.iter().map(|&f| f64::from(f).powi(2)).sum::<f64>()/slice as f64>0.005f64.powi(2)
    }).take(2).count()>=2;
    let left=samples.get(at(a)..gap.start)?;
    let right=samples.get(gap.end..at(z))?;
    // A recognizer can absorb half a second of quiet into the preceding word
    // and label only its final 200 ms a gap. Do not extend that partial interval.
    // Require speech near *both* native edges as well as in each whole word.
    let edge=slice*6;
    if !audible(left) || !audible(right)
        || !audible(&left[left.len().saturating_sub(edge)..])
        || !audible(&right[..right.len().min(edge)])
        || !samples
            .get(gap.clone())?
            .iter()
            .all(|x| x.is_finite() && x.abs() <= 0.0001)
    {
        return None;
    }
    Some(gap)
}

#[derive(Clone)]
pub(in crate::speech) struct Goal {
    pub project: String,
    pub block: String,
    pub revision: u64,
    pub style: String,
    pub voice: String,
    pub lang: String,
    pub take: u32,
    pub audio: String,
    pub timing_proof: String,
    pub projection: Arc<Projection>,
    pub after: u32,
    pub base_ms: u32,
    pub target_ms: u32,
}

pub(in crate::speech) fn attach(d: &mut Prepared, goal: Goal) -> Result<(), String> {
    let s = &d.plan.snapshot;
    if d.variant != "style"
        || d.line.is_some()
        || d.neutral.is_some()
        || d.plan.route != Route::TtsStyle
        || d.plan.engine != "supertonic"
        || d.plan.voice_kind != VoiceKind::Preset
        || d.plan.voice_id != goal.voice
        || s.project_id != goal.project
        || s.block_id != goal.block
        || s.revision != goal.revision
        || s.transition.mode != LinkMode::Off
        || s.transition.source != Source::Library
        || s.language_plan.speech_lang.effective != goal.lang
        || goal.lang.split('-').next() != Some("ru")
        || s.language_plan.speech_lang.engine_code.as_deref() != Some("ru")
        || !s.language_plan.segments.is_empty()
        || d.plan.provenance.get("axis:pace_ratio").map(String::as_str) != Some("native")
        || d.binding.mode != Mode::Explicit
        || d.binding.style_rev.as_ref() != Some(&goal.style)
        || d.binding.intensity.unwrap_or(1.) != 1.
        || d.binding
            .intent
            .as_ref()
            .is_some_and(|s| !s.trim().is_empty())
        || d.binding.focus.as_ref().is_some_and(|s| !s.is_empty())
        || d.binding.axes.as_ref().is_some_and(|a| !a.is_empty())
        // The proof never goes into a regular block binding, not even when
        // the person later accepts this take. A manual pause is a separate edit.
        || d.binding.pauses.as_ref().is_some_and(|ps|!ps.is_empty())
        || d.text != goal.projection.engine
        || !eligible_extension(goal.base_ms, goal.target_ms)
    {
        return Err(unsupported());
    }
    d.input_key = key(&(&d.input_key, FORMAT, goal.after, goal.target_ms))?;
    d.target_key = key(&(
        &d.target_key,
        FORMAT,
        &goal.style,
        goal.base_ms,
        &goal.audio,
    ))?;
    d.plan
        .provenance
        .insert("input_key".into(), d.input_key.clone());
    d.plan
        .provenance
        .insert("target_key".into(), d.target_key.clone());
    d.plan.provenance.insert(
        "style_quiet_baseline".into(),
        key(&(FORMAT, goal.take, &goal.audio, &goal.lang, &goal.timing_proof))?,
    );
    // This is permission to try, not a statement that any sound was changed.
    d.plan
        .provenance
        .insert("style_quiet_request".into(), FORMAT.into());
    d.rhythm = Some(goal);
    Ok(())
}

pub(super) fn recheck(
    p: &SpeechPaths,
    d: &Prepared,
    project: &SpeechProject,
) -> Result<(), String> {
    let Some(want) = d.plan.provenance.get("style_quiet_baseline") else {
        return Ok(());
    };
    if d.plan
        .provenance
        .get("style_quiet_request")
        .map(String::as_str)
        != Some(FORMAT)
    {
        return Err(stale());
    }
    let b = block(project, &d.plan.snapshot.block_id)?;
    let take = b
        .active
        .and_then(|n| b.takes.iter().find(|t| t.n == n))
        .filter(|t| raw_take::timing_candidate(t))
        .ok_or_else(stale)?;
    let hash = raw_take::hash_kept_take_source_until(
        p,
        &d.plan.snapshot.project_id,
        take,
        8 * 1024 * 1024,
        &|| d.live().is_err(),
    )?;
    let lang = &d.plan.snapshot.language_plan.speech_lang.effective;
    let qc = take.qc.as_ref().filter(|q| q.ok() && q.text_checked).ok_or_else(stale)?;
    let proof = qc.timing_proof.as_ref().ok_or_else(stale)?;
    if take.voice != d.plan.voice_id
        || crate::audio::qc::timing_proof(&hash,lang,&qc.timed).as_ref()!=Some(proof)
        || want != &key(&(FORMAT, take.n, &hash, lang, proof))? {
        return Err(stale());
    }
    Ok(())
}

pub(super) struct Change {
    gap: Range<usize>,
    inserted: Range<usize>,
    dry_ms: u32,
}

impl Change {
    /// Check the actual lossless readbacks, including everything after the
    /// insertion (not just the ASR words or a checksum of the final file).
    pub(super) fn verify_untouched_speech(
        &self,
        dry: &[f32],
        final_pcm: &[f32],
    ) -> Result<(), String> {
        if self.inserted.start > dry.len()
            || self.inserted.is_empty()
            || dry.len().checked_add(self.inserted.len()) != Some(final_pcm.len())
            || dry.get(..self.inserted.start) != final_pcm.get(..self.inserted.start)
            || dry.get(self.inserted.start..) != final_pcm.get(self.inserted.end..)
            || !final_pcm
                .get(self.inserted.clone())
                .is_some_and(|s| s.iter().all(|&x| x == 0.))
        {
            return Err(uncertain());
        }
        Ok(())
    }
}

impl Goal {
    fn gap(
        &self,
        samples: &[f32],
        check: &crate::audio::qc::Check,
    ) -> Result<Range<usize>, String> {
        if samples.is_empty()
            || samples.len() > SR as usize * MAX_AUDIO_SECONDS
            || !check.ok()
            || !check.text_checked
            || check.timed.is_empty()
            || samples
                .iter()
                .any(|&x| !x.is_finite() || crate::performance::features::native_sample_clipped(x))
        {
            return Err(uncertain());
        }
        let span = Some([0., samples.len() as f64 / f64::from(SR)]);
        let matches =
            align::compare(&self.projection, &check.timed, span, span).map_err(|_| uncertain())?;
        if !matches.exact() || self.projection.pause(self.after).is_err() {
            return Err(uncertain());
        }
        pure_gap(
            samples,
            SR,
            isolated_words(&matches,self.after).ok_or_else(uncertain)?,
        )
        .ok_or_else(uncertain)
    }

    pub(super) fn extend(
        &self,
        samples: &mut Vec<f32>,
        check: &crate::audio::qc::Check,
    ) -> Result<Change, String> {
        let gap = self.gap(samples, check)?;
        let dry_ms = ms(gap.len(), SR);
        let target = (self.target_ms as usize * SR as usize + 500) / 1000;
        let count = target.checked_sub(gap.len()).ok_or_else(uncertain)?;
        if !eligible_extension(dry_ms, self.target_ms)
            || !eligible_frames(gap.len(), SR,self.target_ms)
            || samples.len() + count > SR as usize * MAX_AUDIO_SECONDS
        {
            return Err(uncertain());
        }
        let at = gap.start + gap.len() / 2;
        samples.splice(at..at, std::iter::repeat_n(0., count));
        Ok(Change {
            gap,
            inserted: at..at + count,
            dry_ms,
        })
    }

    pub(super) fn verify_final(
        &self,
        pcm: &[f32],
        check: &crate::audio::qc::Check,
        edit: &Change,
    ) -> Result<String, String> {
        let final_gap = self.gap(pcm, check)?;
        let count = edit.inserted.len();
        let final_ms = ms(final_gap.len(), SR);
        // Only a small disagreement on the same target words is admissible.
        // Even at the tolerance boundary there must be a measured increase.
        let tolerance = SR as usize / 50;
        if final_gap.start.abs_diff(edit.gap.start) > tolerance
            || final_gap.end.abs_diff(edit.gap.end + count) > tolerance
            || final_gap.start > edit.inserted.start
            || final_gap.end < edit.inserted.end
            || (final_gap.len()*1000).abs_diff(self.target_ms as usize * SR as usize)>20*SR as usize
            || final_ms <= edit.dry_ms
            || !pcm
                .get(edit.inserted.clone())
                .is_some_and(|s| s.iter().all(|&x| x == 0.))
        {
            return Err(uncertain());
        }
        Ok(serde_json::json!({"format":FORMAT,"status":"applied","after":self.after,
            "baselineQuietMs":self.base_ms,"requestedQuietMs":self.target_ms,"dryQuietMs":edit.dry_ms,
            "insertedFrames":count,"finalQuietMs":final_ms,"sampleRate":SR}).to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::qc::Check;
    fn reading() -> Goal {
        let text = "До, потом.";
        let opts = speech_text::prep::Opts {
            lang: "ru",
            voice: None,
            engine: "supertonic",
            entries: &[],
            normalize: true,
            normalize_off: &[],
        };
        Goal {
            project: "p".into(),
            block: "b".into(),
            revision: 1,
            style: "s@1".into(),
            voice: "F1".into(),
            lang: "ru".into(),
            take: 1,
            audio: "a".into(),
            timing_proof: "timing".into(),
            projection: Arc::new(Projection::from_prepared(text, &opts, text, text).unwrap()),
            after: 2,
            base_ms: 150,
            target_ms: 350,
        }
    }
    fn dry() -> Vec<f32> {
        let mut pcm = vec![0.12; SR as usize];
        pcm[(SR / 4) as usize..(SR * 2 / 5) as usize].fill(0.);
        pcm
    }
    fn heard(offset: f64) -> Check {
        Check {
            text_checked: true,
            passed: true,
            timed: vec![
                ("До".into(), 0.05, 0.25),
                ("потом".into(), 0.40 + offset, 0.75 + offset),
            ],
            ..Default::default()
        }
    }
    #[test]
    fn target_quiet_acceptance_is_in_native_frames_not_rounded_milliseconds() {
        for rate in [24000,48000] {
            let hundred=rate as usize/10;
            assert!(eligible_frames(hundred,rate,130));
            assert!(!eligible_frames(hundred-1,rate,130));
            assert!(!eligible_frames(hundred+1,rate,130));
            assert!(!eligible_frames(hundred-1,rate,700));
        }
    }
    #[test]
    fn target_quiet_declines_joined_words_and_isolated_nonzero_samples() {
        let text="Мы ждём, потом уйдём.";
        let opts=speech_text::prep::Opts{lang:"ru",voice:None,engine:"supertonic",entries:&[],normalize:true,normalize_off:&[]};
        let p=Projection::from_prepared(text,&opts,text,text).unwrap();
        let check=|times:&[(&str,f64,f64)]| {
            let timed=times.iter().map(|(s,a,z)|(s.to_string(),*a,*z)).collect::<Vec<_>>();
            let c=align::compare(&p,&timed,Some([0.,1.]),Some([0.,1.])).unwrap();
            isolated_words(&c,7).is_some()
        };
        assert!(check(&[("Мы",0.,0.1),("ждём",0.11,0.3),("потом",0.55,0.7),("уйдём",0.71,0.9)]));
        assert!(!check(&[("Мы ждём",0.,0.3),("потом",0.55,0.7),("уйдём",0.71,0.9)]));
        assert!(!check(&[("Мы",0.,0.1),("ждём",0.11,0.3),("потом уйдём",0.55,0.9)]));
        assert!(!check(&[("Мы",0.,0.1),("ждём",0.11,0.3),(",",0.31,0.41),("потом",0.55,0.7),("уйдём",0.71,0.9)]));
        let mut signal=dry(); signal[..SR as usize/4].fill(0.);signal[SR as usize/10]=0.3;
        assert!(pure_gap(&signal,SR,[[0.05,0.25],[0.4,0.75]]).is_none());
        let mut swallowed=vec![0.12;SR as usize];
        swallowed[SR as usize/5..SR as usize*4/5].fill(0.);
        assert!(pure_gap(&swallowed,SR,[[0.02,0.60],[0.8,0.98]]).is_none());
    }
    #[test]
    fn target_quiet_inserts_only_zeros_and_proves_the_same_two_words_on_readback() {
        let g = reading();
        let original = dry();
        let mut copy = original.clone();
        let change = g.extend(&mut copy, &heard(0.)).unwrap();
        change.verify_untouched_speech(&original, &copy).unwrap();
        let mut altered = copy.clone();
        *altered.last_mut().unwrap() += 0.001;
        assert!(change.verify_untouched_speech(&original, &altered).is_err());
        assert_eq!(change.inserted.len(), (SR / 5) as usize);
        assert_eq!(
            &copy[..change.inserted.start],
            &original[..change.inserted.start]
        );
        assert_eq!(
            &copy[change.inserted.end..],
            &original[change.inserted.start..]
        );
        let verdict = g.verify_final(&copy, &heard(0.20), &change).unwrap();
        let receipt: serde_json::Value = serde_json::from_str(&verdict).unwrap();
        assert_eq!(receipt["format"], FORMAT);
        assert_eq!(receipt["dryQuietMs"], 150);
        assert_eq!(receipt["finalQuietMs"], 350);
        assert!(g.verify_final(&copy, &heard(0.), &change).is_err());
        copy[change.inserted.start + 10] = 0.01;
        assert!(g.verify_final(&copy, &heard(0.20), &change).is_err());
    }
    #[test]
    fn target_quiet_never_edits_breath_clipping_touching_words_or_a_missing_delta() {
        let g = reading();
        let mut pcm = dry();
        let mid = (SR / 3) as usize;
        pcm[mid] = 0.003;
        let original = pcm.clone();
        assert!(g.extend(&mut pcm, &heard(0.)).is_err());
        assert_eq!(pcm, original);
        let mut pcm = dry();
        pcm[0] = 1.;
        assert!(g.extend(&mut pcm, &heard(0.)).is_err());
        for times in [
            vec![("До".into(), 0.05, 0.25), ("потом".into(), 0.25, 0.75)],
            vec![("Нет".into(), 0.05, 0.25), ("потом".into(), 0.4, 0.75)],
            vec![
                ("До".into(), 0.05, 0.25),
                (",".into(), 0.28, 0.33),
                ("потом".into(), 0.4, 0.75),
            ],
        ] {
            let mut check = heard(0.);
            check.timed = times;
            assert!(g.extend(&mut dry(), &check).is_err());
        }
        let mut g = g;
        g.target_ms = 140;
        assert!(g.extend(&mut dry(), &heard(0.)).is_err());
        g.target_ms = 160;
        assert!(g.extend(&mut dry(), &heard(0.)).is_err());
    }
}
