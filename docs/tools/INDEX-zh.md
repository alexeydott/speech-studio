# Speech Studio 工具指南：从哪里开始

[English](INDEX-en.md) · [Русский](INDEX-ru.md) · [Español](INDEX-es.md) · [Français](INDEX-fr.md) · [Português](INDEX-pt.md) · 简体中文

先找到要完成的任务，再按界面步骤操作，或使用下方的 MCP 方法。本指南不是所有参数的译本。已安装版本的 `tools/list` 提供准确的参数定义；不要翻译工具名。要在 MCP 中阅读详细说明，把标题中的主题传给 `studio_guide`，例如 `{"topic":"higgs-lora"}`。各链接均注明完整版的语言。

[Speech Studio 全部功能及快速音色迁移](../../README.zh.md)

[如何对比音色迁移的试听版本](../VOICE-TRANSFER-ZH.md)

## 合并并试用自己的 Higgs 声音模型 · `higgs-lora`

在**设置 → 模型 → 语音合成（TTS）**中安装 Higgs 基础模型，选择本机的 LoRA，给合并后的模型取一个新名字。合并不会切换当前模型。成功后再选用它，用一句新话测试。选择会影响本机所有 Higgs 任务；临时对比结束后应切回原模型。

**MCP:** 用 `higgs_lora_merge` 在 CPU 上启动合并，调用 `studio_wait` 等待，再用 `job_get` 确认成功。只有用户要求切换时才用 `settings_get` / `settings_set` 选择输出**目录**，不要传 GGUF 文件路径。

[详细指南 (英语)](../CUSTOM-VOICE-LORA.md)

## 为局部台词设置语气、停顿或语速 · `tags`

在语音项目中打开文本块的朗读方式编辑器，选中要调整的词。先确认所选引擎和声音支持哪些标签；其他引擎的标签可能被忽略，也可能被读出声。另生成一条试音，保留原录音进行对比。

**MCP:** 先向对应引擎查询 `engine_tags` 再建议标签。语气指示是给引擎的说明，不是替代台词的朗读文本。

[详细指南 (英语)](../mcp-skill.md#speech-voicing)

## 创作播客并配音 · `podcast`

在语音模式选择播客，设置主题、语言和参与者；也可以粘贴对话，每行采用 `姓名: 台词` 格式。合成前先检查脚本，并从声音库为每个角色指定声音。

**MCP:** `podcast_write` 让导演生成一个项目。先检查台词和角色分配，再开始合成；不要把表演说明写进会被念出的台词。

[详细指南 (英语)](../mcp-skill.md#speech-voicing)

## 将选定的章节制作成有声书 · `audiobook`

在语音模式导入书籍。先浏览章节，排除不需要的前置内容，核对旁白和人物台词的划分以及各自的声音。导出前试听衔接处；需要保留章节时，选择 M4B。

**MCP:** `book_preview` 列出章节，`project_create_from_book` 导入选中的章节。`project_cast_characters` 给单章划分角色，仍要核对是否保留原文。合成后调用 `project_export`。

[详细指南 (英语)](../USER-GUIDE.md#an-audiobook-from-a-text-file)

## 用 Jev 比较文本块中已保存的录音 · `jev-clone-selection`

在语音项目的导演审听中，比较同一文本块、相同台词的不同录音，分别听口音和清晰度。这不是声音库中的快速音色迁移对比。Jev 最多只听开头 24 秒；证据不完整时，应回听，不要贸然选出最佳录音。

**MCP:** 使用提示 `select_cloned_take_with_jev`，或用 `block_director_pronunciation` 分别评估各条录音。默认只给建议。只有作者明确授权，且比较结果支持时，才可以切换当前录音。

[详细指南 (英语)](../mcp-skill.md#let-jev-select-a-cloned-take)

## 试读一个俄语重音或一个汉字的读音 · `stress-audition`

先保存文本块并准备一条已有录音。俄语：从块的朗读预览打开重音试读，选中具体位置的单词和元音。普通话：在受支持的 Windows 版 Drama 3 中打开读音编辑器，选中原句的一个汉字，输入一个拼音音节和 1–5 的调号，例如“银行”的“行”填 `hang2`。核对发往引擎的内容，再与单独生成的试读对比。只有作者能采纳，原文不变。

**MCP:** 先读 `block_stress_words`，再调用 `block_stress_agent_preview`。作者在编辑器里批准相符的请求后，可用 `block_stress_agent_render` 和 `block_stress_agent_status` 生成并查询试读。文字识别结果不能验证重音或声调。

[详细指南 (英语)](../STRESS-AUDITION.md)

## 为某处的俄语单词标注国际音标 · `ipa-annotations`

在读音编辑器中，选中目标位置的整个单词。若当前配置支持，可手动输入 IPA，也可请求转写建议。检查草稿后保存注释；要听效果，应另做一次允许的试读。常规合成不会使用这些注释，改动原句后可能需要重新定位单词。

**MCP:** `block_ipa_suggest_request` 向作者请求处理选中的原文范围。编辑器批准后，`block_ipa_suggest_generate` 和 `block_ipa_suggest_status` 返回建议，不代替作者保存注释，也不会合成语音。

[详细指南 (英语)](../IPA-ANNOTATIONS.md)

## 定位俄语发音错误 · `russian-voiceover`

依次比对原文拼写、朗读预览和实际录音。准备后的文本有误，就改相应的词典规则或重音标记；文本正确而声音有误，就只试该处。在 «Хло́пок рос на поле» 一句中，Drama 3 的 `ˈxlopək` 试读曾奏效，但这不是全局替换规则。

**MCP:** `text_prepare` 显示当前的预处理结果；`project_quality` 报告检查情况，但不会判断重音。缩写被正确识别或检查显示绿色，都不能证明发音符合意图。请先听再选。

[详细指南 (俄语)](../RUSSIAN-VOICEOVER-FAQ.md)
