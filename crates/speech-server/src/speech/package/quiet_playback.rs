//! A transported, already rendered target take can be played or mixed intact.
//! Its bounded playback receipt is minted here from a checked archive member.
//! It is not an acting witness: no rendering, approval, or local measurement.
use super::*;
use crate::performance::types::{PerformancePlan,Route};
use crate::speech::{acting::raw_take,project::{Block,Take}};
use std::fs::{self,File};

type Words=Vec<(String,f64,f64)>;
pub(super) type Captions=BTreeMap<String,Words>;
#[derive(Clone,Copy)]
struct PlaybackError;
const ERROR:PlaybackError=PlaybackError;
impl From<PlaybackError> for String{fn from(_:PlaybackError)->String{t!("speechproj-take-playback-mismatch")}}
const RATE:u32=24000;
const LIMIT:u64=8*1024*1024;

#[derive(Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::speech) struct Media{
    version:u32,pid:String,key:String,digest:String,frames:u64,pub words:Words,
}
fn hash(path:&Path)->Result<String,String>{
    crate::setup::sha256_file(path,&crate::jobs::cancelled).map_err(|_|ERROR.to_owned())?
        .ok_or_else(||crate::jobs::CANCELLED.into())
}
fn regular(path:&Path,dir:bool)->Result<(),String>{
    let m=fs::symlink_metadata(path).map_err(|_|ERROR)?;
    #[cfg(windows)] {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400!=0 {return Err(ERROR.into());}
    }
    if m.is_symlink() || (dir && !m.is_dir()) || (!dir && !m.is_file()){return Err(ERROR.into());}
    Ok(())
}
fn recipe<'a>(p:&'a SpeechProject,b:&Block,t:&Take)->Option<&'a PerformancePlan>{
    if !matches!(t.source.as_str(),"acting"|"acting_candidate"){return None;}
    sp::acting::frozen(p,&b.id,t.n).filter(|plan|plan.route==Route::TtsStyle && plan.provenance.contains_key("style_quiet_result"))
}
fn key(b:&Block,t:&Take,plan:&PerformancePlan)->Result<String,String>{
    Ok(sha(&serde_json::to_vec(&("target-audio-only-v1",&b.id,t.n,&t.file,&plan.id,&t.spoken,&t.text)).map_err(|_|ERROR)?))
}
fn directory(dir:&Path)->Result<&str,String>{
    let pid=dir.file_name().and_then(|s|s.to_str()).filter(|s|crate::platform::workspace::is_pid(s)).ok_or(ERROR)?;
    regular(dir,true)?;Ok(pid)
}
fn attributes(path:&Path)->Result<(String,u64),String>{
    use std::io::BufReader;
    regular(path.parent().ok_or(ERROR)?,true)?;regular(path,false)?;
    let f=File::open(path).map_err(|_|ERROR)?;
    if !(42..=LIMIT).contains(&f.metadata().map_err(|_|ERROR)?.len()) {return Err(ERROR.into());}
    let (rate,channels,frames)=raw_take::flac_streaminfo(BufReader::new(f))?;
    if rate!=RATE || channels!=1 || !(u64::from(RATE)/10..=u64::from(RATE)*30).contains(&frames){return Err(ERROR.into());}
    Ok((hash(path)?,frames))
}
// Captions carry only the target recording's literal words and bounded
// monotonic times. Archive text can never certify stresses, tone or authorship.
fn valid_words(words:&Words,t:&Take,frames:u64)->bool{
    if words.is_empty(){return true;}
    use crate::performance::alignment::line::caption_units;
    let mut prev=0.;let limit=frames as f64/f64::from(RATE);
    words.len()<=256 && words.iter().all(|(w,a,z)|{
        let ok=!w.is_empty() && !w.contains(['<','[']) && w.len()<=256 && a.is_finite() && z.is_finite() && *a>=prev && *z>*a && *z<=limit;
        prev = *z;
        ok
    }) && words.iter().flat_map(|(w,_,_)|caption_units(w)).eq(caption_units(&t.spoken))
}
impl Media{
    pub(in crate::speech) fn decode(&self,path:&Path,t:&Take)->Result<Vec<f32>,String>{
        let mut whole=t.clone();whole.cut=None;whole.duration=self.frames as f64/f64::from(RATE);
        let (pcm,rate)=raw_take::staged_mono_flac(path,&whole,&self.digest,&crate::jobs::cancelled)?;
        if rate!=RATE || pcm.len() as u64!=self.frames || hash(path)?!=self.digest {return Err(ERROR.into());}
        Ok(pcm)
    }
}
pub(in crate::speech) fn get(p:&SpeechProject,b:&Block,t:&Take,path:&Path,audition:bool)->Result<Option<Media>,String>{
    if !matches!(t.source.as_str(),"acting"|"acting_candidate") || (t.source=="acting_candidate"&&!audition){return Ok(None);}
    let Some(plan)=recipe(p,b,t) else{return Ok(None);};
    let dir=path.parent().and_then(Path::parent).ok_or(ERROR)?;
    let pid=dir.file_name().and_then(|s|s.to_str()).ok_or(ERROR)?;
    if pid==plan.snapshot.project_id{return Ok(None);}
    if directory(dir)?!=pid || path.parent().and_then(Path::file_name).and_then(|s|s.to_str())!=Some("takes")
        || path.file_name().and_then(|s|s.to_str())!=Some(t.file.as_str()) {return Err(ERROR.into());}
    let id=key(b,t,plan)?;let local=dir.join(".acting-local");
    let receipt=local.join(format!("playback-{id}.json"));
    regular(&local,true)?;regular(&receipt,false)?;
    let mut bytes=Vec::new();
    File::open(receipt).map_err(|_|ERROR)?.take(131073).read_to_end(&mut bytes).map_err(|_|ERROR)?;
    if bytes.len()>131072{return Err(ERROR.into());}
    let media:Media=serde_json::from_slice(&bytes).map_err(|_|ERROR)?;
    if media.version!=1 || media.pid!=pid || media.key!=id ||
        plan.provenance.get("output_sha256")!=Some(&media.digest) || !valid_words(&media.words,t,media.frames)
        || attributes(path)?!=(media.digest.clone(),media.frames){return Err(ERROR.into());}
    Ok(Some(media))
}
pub(super) fn captions(p:&SpeechProject,dir:&Path)->Result<Captions,String>{
    let mut out=Captions::new();
    for b in p.blocks(){for t in &b.takes {
        let Some(plan)=recipe(p,b,t) else{continue;};
        if !safe_asset_name(&t.file){return Err(ERROR.into());}
        let path=dir.join("takes").join(&t.file);
        let words=if let Some(media)=get(p,b,t,&path,true)? {media.words}
        else {
            super::super::jobs::acting::target_rhythm::verified_output(p,b,t,&path,true)?
                .ok_or(ERROR)?.words
        };
        let (_,frames)=attributes(&path)?;
        // If a later engine representation cannot express the checked words,
        // transport the audio intact, but do not export unverified captions.
        let transport=if valid_words(&words,t,frames){words}else{Vec::new()};
        if out.insert(key(b,t,plan)?,transport).is_some(){return Err(ERROR.into());}
    }}
    Ok(out)
}
pub(super) fn digests(p:&SpeechProject)->Result<BTreeMap<&str,&str>,String>{
    let mut out=BTreeMap::new();
    for b in p.blocks(){for t in &b.takes{
        let Some(plan)=recipe(p,b,t) else{continue;};
        let digest=plan.provenance.get("output_sha256").ok_or(ERROR)?.as_str();
        if out.insert(t.file.as_str(),digest).is_some_and(|old|old!=digest){return Err(ERROR.into());}
    }}
    Ok(out)
}
pub(super) fn import(dir:&Path,p:&SpeechProject,m:&Manifest)->Result<(),String>{
    // No audio-only records in legacy/text exports. Their manifests carry no
    // local witnesses; a caller cannot supply an arbitrary witness filename.
    if p.performance.is_none(){return Ok(());}
    let assets:BTreeMap<_,_>=m.assets.iter().map(|a|(a.path.as_str(),a)).collect();
    let mut seen=BTreeSet::new();
    for b in p.blocks(){for t in &b.takes {
        let Some(plan)=recipe(p,b,t) else{continue;};
        if !m.with_audio || !safe_asset_name(&t.file){return Err(ERROR.into());}
        let pid=directory(dir)?;
        if pid==plan.snapshot.project_id{return Err(ERROR.into());}
        let name=format!("audio/{}",t.file);
        let asset=assets.get(name.as_str()).ok_or(ERROR)?;
        if asset.size>LIMIT || plan.provenance.get("output_sha256")!=Some(&asset.sha256){return Err(ERROR.into());}
        let id=key(b,t,plan)?;
        if !seen.insert(id.clone()){return Err(ERROR.into());}
        let path=dir.join("takes").join(&t.file);
        let (digest,frames)=attributes(&path)?;
        if digest!=asset.sha256{return Err(ERROR.into());}
        let words=m.quiet_captions.get(&id).cloned().unwrap_or_default();
        if !valid_words(&words,t,frames){return Err(ERROR.into());}
        let media=Media{version:1,pid:pid.into(),key:id.clone(),digest,frames,words};
        let local=dir.join(".acting-local");fs::create_dir_all(&local).map_err(|_|ERROR)?;regular(&local,true)?;
        let mut receipt=File::create_new(local.join(format!("playback-{id}.json"))).map_err(|_|ERROR)?;
        serde_json::to_writer(&mut receipt,&media).map_err(|_|ERROR)?;receipt.sync_all().map_err(|_|ERROR)?;
    }}
    if m.quiet_captions.keys().any(|k|!seen.contains(k)){return Err(ERROR.into());}
    Ok(())
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn target_quiet_archive_captions_share_russian_engine_mark_and_word_boundaries(){
        let take=|s:&str|Take{spoken:s.into(),..Default::default()};
        let words=vec![("Замок".into(),0.,0.2),("ёж".into(),0.21,0.4),("A1".into(),0.41,0.7)];
        for text in ["З+амок, ёж A1","За\u{0301}мок, ёж A1","За\u{0301}мок, е\u{0308}ж A1"]{
            assert!(valid_words(&words,&take(text),24000),"{text}");
        }
        for text in ["Зам ок, ёж A1","Замок, еж A1","Замок, ёж A2"]{assert!(!valid_words(&words,&take(text),24000));}
    }
}
