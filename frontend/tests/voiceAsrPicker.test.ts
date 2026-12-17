import { createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import { api, type RefSelection, type VoiceAsrOptions, type VoiceEntry } from "../src/lib/api";
import { followJob } from "../src/lib/followJob";
import { SETTINGS_CHANGED } from "../src/lib/mcpBridge";
import { OPEN_SETTINGS_EVENT } from "../src/lib/settingsNav";
import VoiceEditor from "../src/components/voices/VoiceEditor";
import { act_ } from "./support/mount";

vi.mock("react-i18next", async original => ({
  ...await original<typeof import("react-i18next")>(),
  useTranslation: () => ({
    t: (key: string, vars?: {model?: string}) => vars?.model ? key + ":" + vars.model : key,
    i18n: {language:"en"},
  }),
}));
vi.mock("../src/lib/followJob", () => ({followJob:vi.fn()}));
vi.mock("../src/lib/engines", async original => ({
  ...await original<typeof import("../src/lib/engines")>(),
  useEngines: () => [],
}));

const compatible: VoiceAsrOptions = {language:"ru", preferred:"gigaam-v4", models:[
  {id:"gigaam-v4",label:"GigaAM v4"}, {id:"nemotron",label:"Nemotron"},
]};
const voice: VoiceEntry = {
  name:"Reference A", audio:"wav", size:10, transcript:null, photo:null, original:false,
  card:{gender:"",age:"",lang:"ru",tags:[],source:"",consent:"",favorite:false,kind:"clone",
    transcript_auto:false,cleaned:false,variant_of:"",variant:"",license:"",rotate:false,lufs:-20},
};
const cleanups: (() => Promise<void>)[] = [];
afterEach(async () => {
  for (const close of cleanups.splice(0)) await close();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  vi.mocked(followJob).mockReset();
});
async function mount(initial = compatible) {
  let options = initial;
  let refuse = false;
  const calls: Array<{path:string; body:unknown}> = [];
  vi.spyOn(api, "capabilities").mockResolvedValue({selection:{},device:"cpu",tts_quant:"",
    asr_model:"",asr_label:"",ffmpeg:false,languages:[],voice_modes:[]});
  vi.stubGlobal("fetch", vi.fn(async (path: string, init?: RequestInit) => {
    if (path.endsWith("/voices/asr-options?name=Reference%20A")) return Response.json(options);
    const endpoint = ["/voices/transcribe","/voices/ref-select"].find(endpoint => path.endsWith(endpoint));
    if (endpoint) {
      calls.push({path:endpoint,body:JSON.parse(init?.body as string)});
      return refuse ? Response.json({error:"asr_not_available",detail:"Choose Auto or install a compatible model."},{status:409})
        : Response.json({job_id:"job"});
    }
    throw new Error("unexpected request: " + path);
  }));
  const div = document.createElement("div"), root = createRoot(div);
  cleanups.push(() => act_(() => root.unmount()));
  await act_(() => root.render(createElement(VoiceEditor,{
    voice,all:[voice],onClose:vi.fn(),onChanged:vi.fn(),onReload:vi.fn(),onRenamed:vi.fn(),onDeleted:vi.fn(),
  })));
  const picker = div.querySelector<HTMLSelectElement>("#ve-asr")!;
  const button = (key:string) => [...div.querySelectorAll("button")].find(el => el.textContent === key)!;
  const click = (key:string) => act_(() => button(key).click());
  const choose = (model:string) => act_(() => { picker.value=model; picker.dispatchEvent(new Event("change",{bubbles:true})); });
  function changeOptions(next:VoiceAsrOptions) {
    options=next;
    return act_(() => { window.dispatchEvent(new CustomEvent(SETTINGS_CHANGED,{detail:{changed:"settings"}})); });
  }
  return {div,picker,button,click,choose,changeOptions,calls,refuse:() => {refuse=true;}};
}

it("defaults to language-based Auto and shows the completed job's actual model", async () => {
  const m = await mount();
  expect(m.picker.value).toBe("");
  expect(m.picker.options[0].text).toBe("voiceAsr.auto");
  vi.mocked(followJob).mockResolvedValue({transcript:"Example",asr:{id:"nemotron",label:"Actual Nemotron",language:"ru"}});
  await m.click("voices.transcribe");
  expect(m.calls).toEqual([{path:"/voices/transcribe",body:{name:voice.name}}]);
  expect(m.div.querySelector<HTMLTextAreaElement>("#ve-text")?.value).toBe("Example");
  expect(m.div.textContent).toContain("voiceAsr.used:Actual Nemotron");
});

it("sends the manual installed model to transcription and reference analysis", async () => {
  const m = await mount();
  await m.choose("gigaam-v4");
  vi.mocked(followJob).mockResolvedValueOnce({transcript:"Example",asr:{id:"gigaam-v4",label:"GigaAM v4",language:"ru"}});
  await m.click("voices.transcribe");
  const pieces: RefSelection = {source:"current",source_hash:"source",candidates:[],selected:null,
    can_apply_current:false,method:"none",jev:{status:"no_candidates",error:null}};
  vi.mocked(followJob).mockResolvedValueOnce({...pieces,asr:{id:"gigaam-v4",label:"GigaAM v4",language:"ru"}});
  await m.click("voices.findPieces");
  expect(m.calls).toEqual([
    {path:"/voices/transcribe",body:{name:voice.name,asr:"gigaam-v4"}},
    {path:"/voices/ref-select",body:{name:voice.name,source:"auto",asr:"gigaam-v4"}},
  ]);
  expect(m.div.textContent).toContain("voiceAsr.used:GigaAM v4");
  expect(m.div.textContent).not.toContain("voiceAsr.usedSaved");
});

it("never silently switches to Auto or opens setup if a manual model is lost", async () => {
  const m = await mount();
  const settings = vi.fn();
  window.addEventListener(OPEN_SETTINGS_EVENT,settings,{once:true});
  cleanups.push(async () => window.removeEventListener(OPEN_SETTINGS_EVENT,settings));
  await m.choose("nemotron");
  await m.changeOptions({language:"ru",models:[],preferred:null});
  expect(m.picker.value).toBe("nemotron");
  expect(m.div.textContent).toContain("voiceAsr.selectionUnavailable");
  expect(m.div.textContent).toContain("voiceAsr.noCompatible");
  expect(m.button("voices.transcribe").disabled).toBe(true);
  expect(m.button("voices.findPieces").disabled).toBe(true);
  expect(m.calls).toHaveLength(0);
  expect(settings).not.toHaveBeenCalled();
  await m.click("voiceAsr.openModels");
  expect(settings.mock.calls[0][0].detail).toBe("models");
  await m.choose("");
  expect(m.button("voices.transcribe").disabled).toBe(false);
  expect(m.calls).toHaveLength(0);
});

it("keeps manual choice and shows a server rejection without retrying in Auto", async () => {
  const m = await mount();
  m.refuse();
  await m.choose("nemotron");
  await m.click("voices.transcribe");
  expect(m.calls).toEqual([{path:"/voices/transcribe",body:{name:voice.name,asr:"nemotron"}}]);
  expect(m.picker.value).toBe("nemotron");
  expect(m.div.querySelector('[role="alert"]')?.textContent).toBe("Choose Auto or install a compatible model.");
  expect(followJob).not.toHaveBeenCalled();
});

it("advises saving the voice language when manual options cannot be offered", async () => {
  const m = await mount({language:null,models:[],preferred:null});
  expect(m.picker.options).toHaveLength(1);
  expect(m.button("voices.transcribe").disabled).toBe(false);
  expect(m.div.textContent).toContain("voiceAsr.setLanguage");
  expect(m.button("voiceAsr.openModels")).toBeUndefined();
});
