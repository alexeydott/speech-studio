# Ferramentas do Speech Studio: por onde começar

[English](INDEX-en.md) · [Русский](INDEX-ru.md) · [Español](INDEX-es.md) · [Français](INDEX-fr.md) · Português · [简体中文](INDEX-zh.md)

Encontre a tarefa e siga os passos no editor ou a opção via MCP. Este guia prático não traduz cada parâmetro: `tools/list` fornece os esquemas exatos da versão instalada. Não traduza os identificadores das ferramentas. Para instruções detalhadas no MCP, chame `studio_guide` com o tópico que aparece no título, por exemplo `{"topic":"higgs-lora"}`. Cada link informa o idioma do guia completo.

[Todos os recursos do Speech Studio e a transferência rápida de timbre](../../README.pt.md)

[Como comparar as tomadas da transferência de voz](../VOICE-TRANSFER-PT.md)

## Criar e testar um modelo de voz Higgs personalizado · `higgs-lora`

Em **Configurações → Modelos → Voz · TTS**, instale uma base Higgs, selecione a LoRA local e dê um novo nome ao resultado. A fusão não muda o modelo ativo. Aguarde a conclusão, selecione o resultado e teste uma frase nova. A seleção vale para todos os trabalhos Higgs; depois de um teste temporário, restaure o modelo anterior.

**MCP:** `higgs_lora_merge` inicia a fusão na CPU. Aguarde com `studio_wait` e confira o resultado com `job_get`. Se a troca foi solicitada, use `settings_get` / `settings_set` com a **pasta** de saída, não com o arquivo GGUF.

[Guia detalhado (inglês)](../CUSTOM-VOICE-LORA.md)

## Indicar interpretação, pausas ou ritmo · `tags`

Em um bloco de fala, abra o editor de instruções de leitura e selecione as palavras. Confira as marcações aceitas pelo motor e pela voz escolhidos: uma marcação de outro motor pode ser ignorada ou lida em voz alta. Gere outra tomada e preserve a anterior para comparar.

**MCP:** Consulte `engine_tags` para o motor escolhido antes de propor uma marcação. Uma instrução de interpretação não deve substituir o texto falado.

[Guia detalhado (inglês)](../mcp-skill.md#speech-voicing)

## Escrever e narrar um podcast · `podcast`

No modo de fala, escolha um podcast e informe tema, idioma e participantes, ou cole um diálogo com uma linha `Nome: texto` por fala. Revise o roteiro e atribua uma voz da biblioteca a cada participante antes da síntese.

**MCP:** `podcast_write` pede ao diretor que crie um projeto. Verifique as falas e o elenco antes de iniciar a síntese; as instruções de interpretação não fazem parte do texto falado.

[Guia detalhado (inglês)](../mcp-skill.md#speech-voicing)

## Produzir um audiolivro com capítulos selecionados · `audiobook`

Importe o livro no modo de fala. Examine os capítulos, exclua as páginas introdutórias desnecessárias e confira as falas e vozes do narrador e dos personagens. Ouça as transições antes de exportar. Escolha M4B para preservar os capítulos.

**MCP:** `book_preview` lista os capítulos e `project_create_from_book` importa os escolhidos. `project_cast_characters` distribui as falas de um capítulo; verifique se o texto original foi preservado. Após a síntese, use `project_export`.

[Guia detalhado (inglês)](../USER-GUIDE.md#an-audiobook-from-a-text-file)

## Comparar tomadas salvas com o Jev · `jev-clone-selection`

Na revisão do diretor de um projeto, compare tomadas do mesmo bloco com texto idêntico. Ouça a clareza e o sotaque. Esta não é a comparação da transferência rápida da biblioteca de vozes. O Jev escuta no máximo os primeiros 24 segundos; se as evidências forem insuficientes, ouça as tomadas sem declarar uma vencedora.

**MCP:** Use o prompt `select_cloned_take_with_jev` ou avalie cada tomada com `block_director_pronunciation`. O padrão é recomendar. Só ative outra tomada quando o autor delegar expressamente essa decisão e a comparação a justificar.

[Guia detalhado (inglês)](../mcp-skill.md#let-jev-select-a-cloned-take)

## Testar uma sílaba tônica em russo ou a leitura de um caractere em mandarim · `stress-audition`

Comece por um bloco salvo com uma tomada. Para russo, abra o teste de acentuação na prévia de leitura do bloco e selecione a ocorrência e a vogal. Para mandarim em uma versão compatível do Drama 3 para Windows, abra o editor de pronúncia, selecione um caractere e informe uma sílaba com o tom de 1 a 5, como `hang2` em 银行. Confira a entrada do motor e ouça o teste separado. Só o autor escolhe a tomada; o texto original não muda.

**MCP:** Consulte `block_stress_words`, depois prepare `block_stress_agent_preview`. Após o autor autorizar o pedido correspondente no editor, use `block_stress_agent_render` e `block_stress_agent_status`. O reconhecimento não verifica sílabas tônicas nem tons.

[Guia detalhado (inglês)](../STRESS-AUDITION.md)

## Anotar uma palavra russa com IPA · `ipa-annotations`

No editor de pronúncia, selecione a ocorrência inteira da palavra. Com um perfil compatível, insira a transcrição ou solicite uma sugestão. Revise o rascunho, salve a nota e faça um teste separado, se disponível, para ouvi-la. A síntese comum não usa as notas; depois de editar o texto, pode ser necessário vincular a palavra novamente.

**MCP:** `block_ipa_suggest_request` pede ajuda para a seleção exata. Após a autorização no editor, `block_ipa_suggest_generate` e `block_ipa_suggest_status` retornam sugestões. Elas não são salvas automaticamente e nenhum áudio é gerado.

[Guia detalhado (inglês)](../IPA-ANNOTATIONS.md)

## Encontrar a causa de uma pronúncia russa incorreta · `russian-voiceover`

Compare a grafia original, a prévia de leitura e a gravação. Se a preparação estiver errada, corrija a regra do dicionário ou a marca de acento. Se a entrada estiver correta, teste apenas a ocorrência que soou errada. Em «Хло́пок рос на поле», um teste com `ˈxlopək` ajudou no Drama 3; não é uma regra geral de substituição.

**MCP:** `text_prepare` mostra a preparação atual; `project_quality` apresenta as verificações, mas não determina a sílaba tônica. Uma sigla reconhecida ou um indicador verde não comprova a pronúncia desejada. Ouça antes de escolher.

[Guia detalhado (russo)](../RUSSIAN-VOICEOVER-FAQ.md)
