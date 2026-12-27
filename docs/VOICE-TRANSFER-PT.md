# Transferência rápida de voz

[English](VOICE-TRANSFER.md) · [Русский](VOICE-TRANSFER-RU.md) · [Español](VOICE-TRANSFER-ES.md) · [Français](VOICE-TRANSFER-FR.md) · [Português](VOICE-TRANSFER-PT.md) · [中文](VOICE-TRANSFER-ZH.md)

Em **Vozes**, abra **Transferência rápida de voz** na ficha de uma voz ou variante que você tenha permissão para usar. O resultado é uma nova amostra de referência, não um modelo treinado nem a conversão da gravação inteira. A voz original permanece intacta.

Clique em **Ajuda da transferência** na janela de transferência ou escolha **Ajuda → Transferência rápida de voz**. O artigo completo abre na ajuda sem internet; a janela de transferência permanece aberta e nenhum áudio ou texto é enviado.

## Como preparar uma comparação

1. **Ouça o trecho original.** Escolha uma frase completa de uma só pessoa. Para recortar, indique o início e o fim em segundos a partir do começo da gravação e clique em **Preparar trecho**. Respeite o limite exibido: normalmente 12 s, ou 10 s com o adaptador russo do Qwen. No campo superior, escreva exatamente o que a pessoa disse nesse trecho e no idioma original.
2. Escolha um motor instalado e o **Idioma da voz clonada**. Em **Texto para narrar**, escreva o que a nova voz deverá dizer nesse idioma. Não substitua a transcrição original por uma tradução. Em motores como Higgs, Drama 3 e Fish S2 Pro, o idioma da fala é inferido do texto; o menu não garante a pronúncia. Mantenha a mesma frase em todas as tomadas da comparação.
3. Se quiser, use o assistente para traduzir a transcrição ou propor pontuação no texto de destino. Confira nomes, números e sentido antes de aplicar o rascunho. No caso de um serviço externo, confira o destinatário e o texto antes de autorizar o envio. Ele recebe esse texto, o idioma, a duração e o limite de caracteres, mas não recebe áudio nem a representação da voz. O **Agente (MCP)** não pode ser usado como assistente nesta janela: a fila compartilhada não permite enviar o pedido apenas ao agente autorizado. As ferramentas de transferência via MCP continuam disponíveis. Você pode digitar o texto ou usar um modelo local.
4. Gere uma tomada com **Áudio com transcrição** e outra com **Apenas áudio**, se o motor oferecer esse modo. O texto narrado é o mesmo; muda apenas o envio da transcrição do trecho de referência. Para testar o modo, mantenha o mesmo motor e ajustes, trecho, texto e semente. Para ouvir como a geração varia, mantenha o modo e marque **Nova semente**. Motores diferentes não produzem escolhas equivalentes com a mesma semente.

**Compatibilidade.** Qwen3-TTS, Higgs e VoxCPM2 oferecem os dois modos; Audio8, Drama 3 e Fish Audio S2 Pro exigem transcrição. Sempre verifique as opções retornadas. Para russo, se o adaptador estiver instalado, selecione `qwen3-tts-ru` também ao preparar o trecho. Ele aceita `+` antes da vogal tônica ou U+0301 depois dela. Não presuma que os outros motores aceitam essa notação.

## Comparar e salvar

Abra **Comparação às cegas**. O original está identificado; as tomadas recebem letras e são apresentadas em ordem aleatória. Uma tomada permite ouvir a diferença em relação ao original; são necessárias duas para comparar configurações. Escute primeiro o timbre e o registro; depois, as palavras, o ritmo, as pausas e o sotaque. Se não dominar o idioma, peça que alguém que o fale confira a pronúncia. **Mostrar tomadas e medições** revela o motor, o modo e a semente. Com duas ou mais tomadas, o aplicativo avisa se as sementes, os motores ou os ajustes forem diferentes, ou se os ajustes não puderem ser verificados. Na comparação às cegas, o aviso aparece só depois de revelar os detalhes. Ainda é possível escolher pelo som, mas não atribuir a diferença apenas ao modo de referência.

- **Duração e silêncio interno:** duração total e soma das pausas internas de pelo menos 200 ms. A soma não inclui o silêncio no início e no fim. Ela não informa se as pausas caíram nos lugares certos.
- **Altura:** mediana em Hz, distância entre os percentis 10 e 90 em semitons e proporção dos quadros ativos em que foi possível estimar a altura. Com baixa cobertura, a comparação é pouco confiável.
- **WeSpeaker:** similaridade de cosseno entre as representações vocais de cada tomada e do mesmo original. Não é porcentagem, prova de identidade nem nota de pronúncia. Medida indisponível não vale zero; você ainda pode ouvir a tomada.

**Escolher tomada** apenas seleciona. Para guardar o resultado, clique em **Salvar na biblioteca**, use um nome novo e escolha entre agrupá-lo como variante ou criar uma voz independente. Teste uma segunda frase antes de narrar um capítulo. Uma prévia não equivale a uma voz salva; guarde sua escolha antes de mudar o trecho ou os textos.

**Uma tomada de 14,6 s com uma referência de 12 s?** O limite se aplica ao trecho de entrada, não à duração da síntese. Essa tomada pode ser salva. Se depois for usada como referência, prepare um trecho mais curto com uma frase completa. Sem marcações de tempo por palavra, ouça o recorte e transcreva apenas o que ficou nele, não os 14,6 s inteiros. Também é possível gerar uma frase de destino mais curta.

**Ao reabrir.** Enquanto o aplicativo estiver aberto, ele pode recuperar uma comparação recente da mesma versão do original: trecho, transcrição corrigida, idioma e texto de destino, tomadas comparáveis e seleção. Esta janela mantém até oito rascunhos recentes por uma hora após a última atualização. **Recomeçar** ou o salvamento concluído limpa o rascunho. Ao reabrir, verifica se as tomadas ainda existem; se a escolhida não estiver mais disponível, nenhuma outra será selecionada no lugar dela. Se a origem mudar, as tomadas antigas não passam para a nova versão. Para manter uma voz depois de reiniciar, salve-a na biblioteca. Cada tomada corresponde a uma tentativa. Em caso de falha, você pode tentar novamente; nenhuma substituta é escolhida ou salva. Uma semente fixa não garante arquivos idênticos em todos os motores.

## Para agentes (MCP)

1. Consulte `studio_status` e `voices_list`. Chame `voice_transfer_reference` com o nome exato. Confira os motores, `requires_text`, os limites e o ID do trecho; ouça-o com `voice_transfer_sample`.
2. `voice_transfer_suggest` é opcional: `draft` recebe `reference_text`; `phrase` recebe `text`. Confira `assistant.ready` e use `assistant.revision`. Só envie `confirm_send:true` com permissão para o destinatário e o texto indicados. Revise a sugestão. Para cancelar, passe o `job_id` a `job_cancel`. O estúdio para de esperar e não reenvia o pedido. Não pode recuperar texto já enviado nem garantir que o serviço pare de processá-lo.
3. Chame `voice_transfer` com `reference_id`, `source`, `engine`, `lang`, `text`, `seed` e `reference_mode`. Em `with_transcript`, inclua `reference_text`; em `audio_only`, omita-o. Após cada sugestão ou síntese, aguarde com `studio_wait`, verifique o resultado e reproduza cada ID gerado com `voice_transfer_sample`.
4. Somente após a pessoa escolher uma tomada específica, chame `voice_transfer_keep` com seu ID, um nome livre e `selected_by_user:true`. Acrescente `variant` para agrupá-la com a voz original. Não use o ID da referência nem escolha pelo maior valor de WeSpeaker.
