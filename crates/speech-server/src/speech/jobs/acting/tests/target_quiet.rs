//! Uses deterministic substitute PCM and time observations, but the actual
//! scoped proposal, planner, file publication, A/B, re-open, approval and export.
//! This is an engineering fixture, not a listening score or author recording.
use super::*;
use crate::audio::qc::Check;

fn times(gap_ms:u32)->Vec<(String,f64,f64)>{
    let off=f64::from(gap_ms)/1000.;
    [("Я",0.02,0.15),("же",0.16,0.30),("сказал",0.32,0.6),("что",0.60+off,0.77+off),("вернусь",0.79+off,1.04+off)]
        .map(|(w,a,z)|(w.into(),a,z)).to_vec()
}
fn target_pcm()->Vec<f32>{
    let mut x=wave(0.3);
    x[(SR*6/10) as usize..(SR*15/10) as usize].fill(0.);
    x
}
pub(in crate::speech) fn seed(p:&SpeechPaths,pid:&str,proj:&mut SpeechProject)->String{
    proj.settings.qc.asr_check=false;proj.settings.qc.similarity=false;
    proj.settings.qc.heuristics.clear();proj.settings.qc.takes=1;
    let mut b=proj.chapters[0].blocks[0].clone();
    // Hand-authored markup is intentionally not eligible. Use the supported
    // plain target plus a real project dictionary stress, like a normal book.
    proj.dictionary.push(crate::text::pron_dict::Entry{id:"targetstress".into(),find:"вернусь".into(),say:"верн+усь".into(),..Default::default()});
    let bid=sp::new_id();b.id=bid.clone();b.text=TEXT.into();b.voice=Some("F5".into());b.engine=Some("supertonic".into());
    let dir=takes_dir(p,pid);fs::create_dir_all(&dir).unwrap();let file=dir.join("rhythm-baseline.wav");
    crate::audio::wavio::write_mono_f32(&file,&target_pcm(),SR).unwrap();
    let digest=source::hash(&file).unwrap();let timed=times(900);
    let qc=Check{passed:true,text_checked:true,timing_proof:crate::audio::qc::timing_proof(&digest,"ru",&timed),timed,..Default::default()};
    proj.chapters[0].blocks.push(b);
    let b=proj.blocks().find(|b|b.id==bid).unwrap();
    let key=block_key(p,proj,b).unwrap();
    let take=Take{n:1,file:"rhythm-baseline.wav".into(),duration:2.,fit_stretch:1.,native_speed:1.,voice:"F5".into(),
        bytes:fs::metadata(file).unwrap().len(),source:"synth".into(),text:TEXT.into(),spoken:"Я же сказал, что верну\u{0301}сь".into(),key,qc:Some(qc),..Default::default()};
    let b=proj.block_mut(&bid).unwrap();b.takes.push(take);b.active=Some(1);
    bid
}

pub(in crate::speech) fn roundtrip(p:&SpeechPaths,pid:&str,bid:&str,d:&Prepared) {
    let want=d.rhythm.as_ref().unwrap().target_ms;
    assert!(want>1220 && want<=1500,"fixture must expose the ordinary 1200 ms export clamp: {want}");
    assert!(d.binding.pauses.as_ref().is_none_or(|xs|xs.is_empty()));
    let mut r=request(d);r.performance.seed=Some(d.params.seed.to_string());
    let before=storage::load(&p.workspace,pid).unwrap();
    let old=block(&before,bid).unwrap().takes[0].clone();
    for (hz,where_) in [(24000,0),(48000,1)] {
        let clipped=render::synth(d,&before,block(&before,bid).unwrap(),|req|{
            let mut samples=target_pcm(); samples[where_]=1.;
            Ok(tts_host::Synth{samples,sr:hz,seed:req.params.seed,temperature:req.params.temperature,
                defects:vec![],seconds:0.01,flawed:None})
        });
        assert!(clipped.is_err(),"a fade or resampler must never hide source clipping");
    }
    let old_sha=source::hash(&takes_dir(p,pid).join(&old.file)).unwrap();
    let synth=|req:&tts_host::Request| {
        assert_eq!(req.text,d.text);assert_eq!(req.preset,Some("F5"));assert!(req.ref_wav.is_none());
        Ok(tts_host::Synth{samples:target_pcm(),sr:SR as i32,seed:req.params.seed,temperature:req.params.temperature,
            defects:vec![],seconds:0.01,flawed:None})
    };
    let mut n=0;
    let made=execute(p,(pid, bid),d,&r,&d.plan.losses,synth,|_,_,_,_,_|{
        let gap=if n==0{900}else{want};n+=1;
        Ok(Check{passed:true,text_checked:true,timed:times(gap),..Default::default()})
    }).unwrap();
    assert_eq!(n,2);assert_eq!(made["style_quiet_result"]["finalQuietMs"],want);
    let (saved,rev)=storage::load_with_revision(&p.workspace,pid).unwrap();
    let b=block(&saved,bid).unwrap();assert_eq!((b.active,b.approved_take),(Some(1),None));assert_eq!(b.takes[0],old);
    let t=b.takes.iter().find(|t|t.n==d.number).unwrap();let sound=takes_dir(p,pid).join(&t.file);
    assert_eq!(take_check_pace(&saved,b,t),tts_host::pace_of(d.params.speed));
    for actual in [0.84,1.26] {
        let mut history=saved.clone();
        let h=history.performance.as_mut().unwrap().plans.as_mut().unwrap().iter_mut().find(|h|h.id==d.plan.id).unwrap();
        h.provenance.insert("rendered_native_speed".into(),actual.to_string());
        assert_eq!(take_check_pace(&history,b,t),tts_host::pace_of(actual));
    }
    let retained=source::hash(&sound).unwrap();
    assert!(target_rhythm::verified_output(&saved,b,t,&sound,true).unwrap().is_some());
    assert!(target_rhythm::verified_output(&saved,b,t,&sound,false).unwrap().is_none());
    let restored=attestation::reattest(p,pid,bid,rev,&d.plan.id,d.number,std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false))).unwrap();
    let compared=crate::speech::director_review::compare_neighbors_fixture(p,pid,bid,d.number).unwrap();
    let mut approval=first(&restored);approval.approved_take=Some(old.n);approval.selection=Selection::Approve;
    approval.mode=Some(crate::performance::types::ComparisonMode::Neighbors);
    approval.fingerprint=compared["fingerprint"].as_str().map(str::to_owned);
    approval.comparison=compared["comparison"].as_str().map(str::to_owned);
    let check=|proj:&SpeechProject,b:&Block,t:&Take,req:&Accept|crate::speech::director_review::verify_performance_pair(p,pid,proj,b,t,req);
    let mut denied=approval.clone();denied.confirmed=false;
    assert!(accept(p,pid,bid,&restored,&denied,check).is_err());
    accept(p,pid,bid,&restored,&approval,check).unwrap();
    let reopened=storage::load(&p.workspace,pid).unwrap();let b=block(&reopened,bid).unwrap();
    let t=b.takes.iter().find(|t|t.n==d.number).unwrap();
    assert_eq!((b.active,b.approved_take),(Some(t.n),Some(t.n)));
    assert_eq!(b.takes[0],old);assert_eq!(source::hash(&sound).unwrap(),retained);
    assert_eq!(source::hash(&takes_dir(p,pid).join(&old.file)).unwrap(),old_sha);
    assert!(crate::speech::project::acting::binding(&reopened,b).and_then(|b|b.pauses.as_deref()).unwrap_or_default().is_empty());
    assert!(target_rhythm::verified_output(&reopened,b,t,&sound,false).unwrap().is_some());
    let mut other=t.clone();other.n+=10;
    assert!(target_rhythm::verified_output(&reopened,b,&other,&sound,true).unwrap().is_none());
    let mut relabel=t.clone();relabel.source="synth".into();
    assert!(target_rhythm::verified_output(&reopened,b,&relabel,&sound,true).unwrap().is_none());
    // Compare the actual subtitle positions and exported PCM against the reviewed gap.
    let dir=tempfile::tempdir().unwrap();
    let clip=voice_clip(&reopened,b,t,&sound,&dir.path().join("chapter.wav")).unwrap();
    assert!((clip.words[3].1-clip.words[2].2-f64::from(want)/1000.).abs()<0.001);
    let before_audio=|word:&(String,f64,f64)| (word.2*f64::from(SR)).round() as usize;
    let gap_start=before_audio(&clip.words[2]);
    let gap_end=(clip.words[3].1*f64::from(SR)).round() as usize;
    assert!(clip.samples[gap_start..gap_end].iter().all(|v|v.abs()<0.0001));
    let opts=ExportOpts{format:"wav".into(),chapter:None,per_block:true,part_minutes:None,per_chapter:false,stems:false,allow_duration:false,allow_unvoiced:false,quality:Default::default()};
    let files=export_clips(p,pid,&reopened,&[b],&opts,dir.path(),&|_|{}).unwrap();
    let exported=p.workspace.join(pid).join("exports").join(files["files"][0].as_str().unwrap());
    let (wav,rate)=crate::audio::wavio::read_mono_f32(&exported).unwrap();
    let longest=wav.split(|v|v.abs()>0.0001).map(|x|x.len()).max().unwrap_or_default();
    assert!(longest as f64/f64::from(rate)>=f64::from(want)/1000.-0.002);
    // This is the normal application recheck; sound-only QC intentionally has
    // no live transcript/timings. It must not destroy the earlier audio proof,
    // imply new human approval, or collapse the verified pause during export.
    let selected=t.n;
    eprintln!("fixture: checking the accepted audio without a speech model");
    check_takes(p,pid,&BTreeMap::from([(bid.to_owned(),vec![selected])]),false,false,&|ev|{
        assert_ne!(ev["stage"],"download","offline sound-only fixture must not install components");
    }).unwrap();
    let after=storage::load(&p.workspace,pid).unwrap();let b=block(&after,bid).unwrap();
    let t=b.takes.iter().find(|t|t.n==selected).unwrap();let q=t.qc.as_ref().unwrap();
    assert!(q.passed&&!q.text_checked&&q.timed.is_empty());
    assert_eq!((b.active,b.approved_take),(Some(selected),Some(selected)));
    assert!(target_rhythm::verified_output(&after,b,t,&sound,false).unwrap().is_some());
    let after_clip=voice_clip(&after,b,t,&sound,&dir.path().join("post-check.wav")).unwrap();
    assert_eq!(clip.words,after_clip.words);assert_eq!(clip.samples,after_clip.samples);
    // A failing or differently segmented later ASR is not a caption source for
    // an unchanged take whose original, target-only timestamps are sealed.
    let mut failed=t.clone();
    let noisy=failed.qc.as_mut().unwrap();noisy.passed=false;noisy.text_checked=true;
    noisy.timed=vec![("wrong".into(),0.,0.3)];
    let after_failed=voice_clip(&after,b,&failed,&sound,&dir.path().join("post-failed-asr.wav")).unwrap();
    assert_eq!(after_failed.words,clip.words);
    let repeated=export_clips(p,pid,&after,&[b],&opts,dir.path(),&|_|{}).unwrap();
    let after_file=p.workspace.join(pid).join("exports").join(repeated["files"][0].as_str().unwrap());
    assert_eq!(crate::audio::wavio::read_mono_f32(&after_file).unwrap().0,wav);
    assert_eq!(source::hash(&sound).unwrap(),retained);
    // Normal package -> new project -> listen and export the already recorded
    // rendition. No source sample, local approval receipt, or ability to
    // regenerate/reattest is transported.
    eprintln!("fixture: checking portable media without local approval");
    let (name,_)=crate::speech::package::pack(p,pid,true).unwrap();
    let bytes=fs::read(p.workspace.join(pid).join("exports").join(name)).unwrap();
    let zip=zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
    assert!(zip.file_names().all(|name|name.is_ok_and(|name|!name.contains(".acting-local"))));
    drop(zip);
    // Valid member hashes and audio, invalid target caption in the manifest:
    // rejection takes place after media preparation, leaves no visible ID,
    // private directory or recording/library changes on the unpaired path.
    use std::io::{Read,Write};
    let variant=|invalid_captions:bool|{
    let mut zip=zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
    let mut output=zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for i in 0..zip.len(){let mut f=zip.by_index(i).unwrap();let path=f.name().unwrap().to_string();let mut data=Vec::new();
        f.read_to_end(&mut data).unwrap();
        if path=="voices.zip"{continue;}
        if path=="manifest.json"{
            let mut m:Value=serde_json::from_slice(&data).unwrap();
            if invalid_captions{m["quiet_captions"].as_object_mut().unwrap().values_mut().next().unwrap()[0][0]=json!("unrelated");}
            else{m.as_object_mut().unwrap().remove("quiet_captions");}
            m["assets"].as_array_mut().unwrap().retain(|x|x["path"]!="voices.zip");
            m["voices"]=json!([]);data=serde_json::to_vec(&m).unwrap();
        }
        output.start_file(path,zip::write::SimpleFileOptions::default()).unwrap();output.write_all(&data).unwrap();
    }
    output.finish().unwrap().into_inner()};
    let invalid=variant(true);
    let list=||fs::read_dir(&p.workspace).unwrap().map(|e|e.unwrap().file_name()).collect::<std::collections::BTreeSet<_>>();
    let entries=list();assert!(crate::speech::package::unpack(p,&invalid).is_err());assert_eq!(list(),entries);
    // A genuine old package can play the exact audio; it must not acquire
    // subtitles from unrelated contents of a later, even nominally passing QC.
    let (no_captions,_)=crate::speech::package::unpack(p,&variant(false)).unwrap();
    let media_only=storage::load(&p.workspace,&no_captions).unwrap();let mb=block(&media_only,bid).unwrap();
    let mut mt=mb.takes.iter().find(|x|x.n==selected).unwrap().clone();
    mt.qc=Some(Check{passed:true,text_checked:true,timed:vec![("unrelated".into(),0.,0.3)],..Default::default()});
    let plain=voice_clip(&media_only,mb,&mt,&takes_dir(p,&no_captions).join(&mt.file),&dir.path().join("old-package.wav")).unwrap();
    assert_eq!(plain.samples,clip.samples);assert!(plain.words.is_empty());
    let (imported,_)=crate::speech::package::unpack(p,&bytes).unwrap();assert_ne!(imported,pid);
    let (copy,copy_rev)=crate::speech::load_with_revision(&p.workspace,&imported).unwrap();
    let cb=block(&copy,bid).unwrap();let ct=cb.takes.iter().find(|x|x.n==selected).unwrap();
    let cfile=takes_dir(p,&imported).join(&ct.file);assert_eq!(source::hash(&cfile).unwrap(),retained);
    assert!(target_rhythm::verified_output(&copy,cb,ct,&cfile,true).unwrap().is_none());
    assert!(!ctx::frozen_with_meta(&copy,bid,selected).unwrap().1.reproducible);
    assert!(attestation::reattest(p,&imported,bid,copy_rev,&d.plan.id,selected,
        std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false))).is_err());
    let copied=voice_clip(&copy,cb,ct,&cfile,&dir.path().join("transported.wav")).unwrap();
    assert_eq!(copied.words,clip.words);assert_eq!(copied.samples,clip.samples);
    assert!(copied.samples[gap_start..gap_end].iter().all(|v|v.abs()<0.0001));
    let files=export_clips(p,&imported,&copy,&[cb],&opts,dir.path(),&|_|{}).unwrap();
    let path=p.workspace.join(&imported).join("exports").join(files["files"][0].as_str().unwrap());
    let (copy_wav,_)=crate::audio::wavio::read_mono_f32(&path).unwrap();
    assert_eq!(copy_wav,wav);
    assert!(crate::speech::acting::raw_take::staged_mono_flac(&cfile,ct,&"0".repeat(64),&||false).is_err());
    let mut bad=fs::read(&cfile).unwrap();let end=bad.len()-1;bad[end]^=1;fs::write(&cfile,bad).unwrap();
    assert!(voice_clip(&copy,cb,ct,&cfile,&dir.path().join("foreign-damaged.wav")).is_err());
    // Same filename and length, changed bytes: refuse export before decoding,
    // rather than falling back to the ordinary trimming policy.
    let mut changed=fs::read(&sound).unwrap();let last=changed.len()-1;changed[last]^=1;
    fs::write(&sound,changed).unwrap();
    assert!(target_rhythm::verified_output(&after,b,t,&sound,false).is_err());
    assert!(voice_clip(&after,b,t,&sound,&dir.path().join("must-not-decode.wav")).is_err());
    assert!(!dir.path().join("must-not-decode.wav").exists());
}
