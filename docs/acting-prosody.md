# Checking pauses and intonation / Проверка пауз и интонации

[English](#english) · [Русский](#русский) · [Español](#español) · [Français](#français) · [Português](#português) · [简体中文](#简体中文)

## English

With experimental Acting enabled, open a current A/B comparison of two saved takes
for the same wording and block. Listen before revealing the sides. After reveal,
choose **Check prosody** beside the take. This version can use verified word
timing from an unchanged, untrimmed take from ordinary synthesis. When evidence
is missing or stale, it does not start recognition or download a model. If the
Director offers **Check speech timing** for the active take, use it separately.
Otherwise synthesize a new ordinary take with text checking enabled, then reopen
the comparison. An unchecked status is not an instruction to unlock or edit a take.
If the text has complex markup or the pronunciation dictionary uses complex
rules, the check may be unavailable. This does not change how audio is synthesized.

This candidate workflow is still being verified. An old generic QC verdict
alone does not require a new synthesis when the saved word times are verified
for the exact unchanged audio. A newly created plain Director candidate can
collect temporary word timing when **Text check** is enabled: a local Russian
or Mandarin reading, with no changed voice or rate, match to the previous take,
or processing. Its timing observation uses only an installed compatible
recognizer. It is valid only in the same running app, at the current revision,
for no more than 30 minutes (up to 16 recent results). Older, processed and
direct Acting candidates are not automatically eligible. Nothing here changes
approval or acceptance.

Word timing, quiet inside a Russian compound, punctuation, rhythm and
relative pitch are separate observations. A quiet marker is a place to listen
in the original saved take, not a chapter timecode or a recommendation to edit.
Punctuation markers cover only a comma, colon or semicolon immediately
after an eligible Russian compound. A closing quote between the word and
the mark is not covered.
No match, or not measured, is not a pass. Pitch does not measure intent, lexical
stress, accent, or voice quality. This view does not change or approve a take.

Cancel asks the current editor to stop the local check and discards any late result. Wait for it to settle before retrying.

An authorized MCP operator can request the block through the advertised
`prosody` handoff. It opens an unselected comparison only; the person chooses
and reveals the takes. No observations, media or approvals are available by
polling the proposal.

## Русский

Включите экспериментальный актёрский режим. Откройте актуальное сравнение двух
сохранённых дублей одного блока с одинаковым текстом. Сначала прослушайте стороны,
затем раскройте их и нажмите **Проверить паузы и интонацию** у нужного дубля. Эта версия
использует подтверждённые отметки времени слов из неизменённого и необрезанного
дубля обычного синтеза.
Если таких отметок нет или они устарели, проверка не запускает распознавание и не
скачивает модель. Если для активного дубля доступна **Проверка таймингов речи**,
запустите её отдельно. Иначе создайте новый обычный дубль с включённой проверкой
текста и откройте сравнение заново.
Сложная разметка текста или сложные правила словаря произношения могут сделать
эту проверку недоступной. На синтез это не влияет.

Этот сценарий для новых дублей ещё проверяется. Старый общий вердикт о
качестве не требует повторного синтеза, если тайминги уже подтверждены именно
для неизменённого файла. Новый обычный режиссёрский дубль может получить
временные тайминги при включённой **Проверке текста**: локальное чтение на
русском или путунхуа без смены голоса или темпа, подстройки к предыдущему
дублю и обработки. Для этой проверки используется только установленное
совместимое распознавание. Отметки действуют в том же сеансе программы, пока сохранённая версия проекта
не изменилась, и не дольше 30 минут (не более 16 последних
результатов). Старые, обработанные и созданные напрямую в актёрском режиме
дубли не становятся доступными автоматически. Проверка не утверждает дубль.

Время слов, тишина внутри русского сложного слова, пунктуация, ритм и
относительная высота тона — разные наблюдения. Указанное время отсчитывается от
начала сохранённого дубля, а не главы. Из знаков препинания учитываются
только запятая, двоеточие или точка с запятой сразу после подходящего
русского сложного слова. Если между словом и знаком стоят закрывающие
кавычки, отметки не будет. Неподтверждённый результат не означает,
что проблем нет. Высота тона не оценивает замысел, ударения, акцент или качество
голоса. Проверка ничего не редактирует и не утверждает.

Кнопка «Отмена» останавливает проверку в текущем редакторе и скрывает результат, если он пришёл поздно. Дождитесь завершения перед новым запуском.

Если режим `prosody` доступен через MCP, агент может предложить открыть сравнение
указанного блока без выбора дубля. Стороны выбирает и раскрывает человек.
Статус запроса не передаёт наблюдения, аудио или право утверждать дубль.

## Español

Con la interpretación experimental activada, compara dos tomas guardadas del
mismo bloque con el mismo texto. Escucha antes de revelar los lados. Luego,
pulsa **Revisar la prosodia** junto a la toma elegida. La revisión usa los
tiempos verificados de una toma intacta de síntesis normal. Si faltan o no
coinciden, no inicia un reconocimiento ni descarga un modelo. Para una toma
compatible, usa por separado la comprobación de tiempos si se ofrece para la
toma activa. Si no está disponible, sintetiza una toma nueva con la comprobación
de texto activada y vuelve a abrir la comparación.
Si el texto contiene marcas complejas o el diccionario de pronunciación usa
reglas complejas, puede que la revisión no esté disponible. Esto no cambia
cómo se sintetiza el audio.

El análisis de candidatos nuevos aún se está verificando. Un resultado antiguo
de control general no obliga a sintetizar otra vez si los tiempos ya están
verificados para el mismo audio intacto. Una toma nueva y normal del Director
puede conservar durante un tiempo las marcas de cada palabra si está activado
**Comprobar texto**: lectura local
en ruso o mandarín, sin cambiar voz o velocidad, sin ajuste a la toma anterior y
sin procesamiento. Solo usa un reconocedor compatible ya instalado. La evidencia
es válida mientras siga abierta la aplicación y no cambie la versión guardada
del proyecto, durante un máximo de 30 minutos
(hasta 16 registros recientes). Las tomas antiguas, procesadas o creadas
directamente en el modo de interpretación no cumplen los requisitos por
defecto. Esto no concede aprobación.

Los tiempos de palabras, los silencios internos de compuestos rusos, la
puntuación, el ritmo y el tono relativo se muestran por separado. Los
tiempos se cuentan desde el comienzo de la toma guardada, no desde el capítulo.
La puntuación solo incluye coma, dos puntos o punto y coma inmediatamente
después de un compuesto ruso apto. Si entre la palabra y el signo hay una
comilla de cierre, el signo no se marca.
Un resultado sin verificar no es un visto bueno. El tono no evalúa la intención,
la acentuación, el acento ni la calidad de la voz. No se cambia ni se aprueba
ninguna toma.

Cancelar solicita detener la comprobación local y descarta resultados tardíos. Espera a que termine antes de repetirla.

Cuando MCP anuncie `prosody`, un agente autorizado puede pedir que se abra la
comparación de un bloque sin preseleccionar una toma. La persona elige y revela
los lados. El estado de la propuesta no devuelve observaciones, audio ni
permisos de aprobación.

## Français

Après avoir activé le jeu d’acteur expérimental, ouvrez la comparaison de deux
prises enregistrées du même bloc et du même texte. Écoutez avant de révéler les
côtés. Ensuite, choisissez **Vérifier la prosodie** près de la prise voulue. La
vérification utilise le minutage établi d’une prise de synthèse ordinaire intacte.
Si ce minutage manque ou ne correspond plus, aucune reconnaissance ni aucun
téléchargement ne démarre. Si la vérification du minutage est proposée pour la
prise active, lancez-la séparément. Sinon, synthétisez une nouvelle prise avec
la vérification du texte activée, puis rouvrez la comparaison.
Si le texte contient des balises complexes ou si le dictionnaire de prononciation
utilise des règles complexes, la vérification peut être indisponible. Cela ne
change pas la façon dont le son est synthétisé.

Le traitement des nouvelles prises candidates est encore en cours de
vérification. Un ancien verdict général n’impose pas une nouvelle synthèse si le
minutage de l’audio intact a déjà été vérifié. Avec la **Vérification du texte**,
une nouvelle prise ordinaire du Directeur peut obtenir un minutage temporaire :
lecture locale en russe ou en mandarin, sans changement de voix ou de débit,
sans alignement sur la prise précédente et sans traitement. Seul un
modèle de reconnaissance compatible déjà installé est utilisé. Ces repères sont
valables tant que l’application reste ouverte et que la version enregistrée du
projet n’a pas changé, pendant 30 minutes au maximum (16 relevés
récents au plus). Les prises anciennes, traitées ou créées directement dans le
mode de jeu d’acteur ne sont pas automatiquement admissibles. Cela ne vaut
pas approbation.

Le minutage des mots, les silences dans les mots composés russes, la ponctuation,
le rythme et la hauteur relative restent distincts. Les repères partent
du début de la prise, non du chapitre. Seuls une virgule, un deux-points
ou un point-virgule placé immédiatement après un composé russe admissible
sont couverts. Un guillemet fermant entre le mot et le signe n’est pas pris
en compte. Un résultat non vérifié n’est pas un
feu vert. La hauteur ne juge ni l’intention, ni l’accentuation, ni l’accent, ni
la qualité de la voix. Aucune prise n’est modifiée ni approuvée.

Annuler demande l’arrêt de la vérification locale et écarte tout résultat tardif. Attendez sa fin avant de réessayer.

Lorsque MCP annonce `prosody`, un agent autorisé peut proposer d’ouvrir la
comparaison d’un bloc sans présélectionner de prise. La personne choisit et
révèle les côtés. Le statut ne retourne aucune observation, aucun audio et
aucune autorisation d’approbation.

## Português

Com a interpretação experimental ativada, abra uma comparação de duas tomadas
salvas do mesmo bloco e texto. Escute antes de revelar os lados. Depois, escolha
**Verificar a prosódia** junto à tomada desejada. A verificação usa tempos de
palavras já confirmados em uma tomada de síntese normal, sem alterações nem
cortes. Se faltarem ou não corresponderem mais, o programa não inicia o
reconhecimento nem baixa um modelo. Para uma
tomada compatível, verifique os tempos separadamente se a opção aparecer para
a tomada ativa. Caso contrário, sintetize uma nova tomada com a conferência de
texto ativada e reabra a comparação.
Se o texto usar marcações complexas ou se o dicionário de pronúncia tiver regras
complexas, talvez a verificação não esteja disponível. Isso não muda a forma
como o áudio é sintetizado.

O fluxo para novas tomadas candidatas ainda está em verificação. Um parecer
geral antigo não exige nova síntese se os tempos já foram verificados para o
mesmo áudio intacto. Com a **Conferência de texto** ativa, uma nova tomada
normal do Diretor pode obter tempos temporários: leitura local em russo ou
mandarim sem trocar a voz ou o ritmo, sem ajuste à tomada anterior e sem
processamento. Só é usado um modelo de reconhecimento compatível já instalado.
As marcas de tempo valem nesta sessão do programa, enquanto a versão salva do
projeto não mudar, por até 30 minutos (no máximo 16
registros recentes). Tomadas antigas, processadas ou criadas diretamente no
modo de interpretação não ficam disponíveis para verificação automaticamente. Isso não aprova
a tomada.

Tempos das palavras, silêncio interno em compostos russos, pontuação, ritmo
e altura relativa do tom são observações separadas. Os tempos começam na tomada
salva, não no capítulo. A pontuação inclui apenas vírgula, dois-pontos ou
ponto e vírgula imediatamente após um composto russo elegível. Aspas de
fechamento entre a palavra e o sinal ainda não são contempladas. Um resultado
não verificado não é um sinal de aprovação.
O tom não mede intenção, tonicidade, sotaque ou qualidade vocal. Nenhuma tomada
é alterada ou aprovada.

Cancelar solicita a interrupção da verificação local e descarta resultados tardios. Aguarde o fim antes de tentar de novo.

Quando o MCP anunciar `prosody`, um agente autorizado pode propor abrir a
comparação de um bloco sem selecionar uma tomada. A pessoa escolhe e revela os
lados. O estado da proposta não devolve observações, áudio nem autorização de
aprovação.

## 简体中文

启用实验性表演模式后，打开同一文本块、相同读法的两个已保存版本的对比。
先盲听再揭示两侧，然后在要检查的版本旁选择 **检查韵律**。此版本只使用未经修改或
裁剪的常规合成版本中已经验证的词语时间。如果缺少时间或时间不再匹配，不会启动识别
或下载模型。如果当前版本可以单独检查语音时间，请先检查；否则，请启用文本检查，
重新进行一次常规合成，再重新打开对比。
如果文本包含复杂标记，或发音词典使用复杂规则，可能无法执行这项检查。
这不会改变音频的合成方式。

新候选版本的检查仍在验证中。如果未更改的音频已有经过验证的词语时间，
仅因旧的通用质检结论不佳，不必重新合成。开启**文本检查**后，新生成的普通
导演候选版本可以获取临时词语时间：仅支持俄语或普通话的本地读法，不切换
声音或速度，不匹配上一版本，也不做音频处理。检查只使用已安装的兼容识别器。
结果仅在本次程序运行期间有效；保存的项目版本一旦变化，结果就会失效。
结果最长保留 30 分钟，最多保留最近 16 条。
旧版本、经处理的版本或直接通过表演模式生成的版本不会自动符合条件。检查不会批准版本。

词语时间、俄语复合词内部的安静区间、标点、声学节奏和相对音高分别显示。提示时间
从已保存版本的开头算起，不是章节或拼接预览的时间。标点检查仅涵盖紧跟在
合格俄语复合词后的逗号、冒号或分号。如果词与标点之间有右引号，则暂不支持。
未验证并不代表通过。音高不评判
表达意图、重音、口音或音质；检查不会修改或批准版本。

选择“取消”会请求停止当前编辑器的本地检查，并丢弃迟到的结果。请等当前检查结束后再重试。

只有 MCP 为当前文本块公布 `prosody` 时，获授权的代理才能提议打开对比，不能预选
版本。由用户选择版本并揭示两侧。查询提议状态不会得到观测结果、音频或审批权限。

## Temporary audition / Временное прослушивание

**English.** After revealing a same-text **Line** comparison, check prosody. If
the check confirms a quiet gap inside a word and offers the controls, open the
original at that gap, or choose **Listen to a copy with a shorter pause**. The
player cues both versions a little before the edit, in a separate player from
A/B, and waits for Play. The original break interval and the exact removed
portion are shown separately. The copy touches only verified in-word silence. It leaves
the comma pause, original, and chosen take alone. Closing, hiding the window or
changing comparison discards the copy; there is no saved take or export.
No control means no edit.

**Русский.** Откройте стороны сравнения **Реплика** с тем же текстом и проверьте
паузы и интонацию. Если проверка подтвердила разрыв внутри слова и показала
кнопки, откройте оригинал к месту паузы или нажмите **Прослушать копию с короткой
паузой**. Отдельный плеер ставит обе версии чуть раньше правки, но не запускает
звук. Время всей тишины и границы удаляемого участка показаны отдельно. Сокращается
только подтверждённая тишина внутри слова в копии. Оригинал, пауза у запятой и
выбор дубля остаются прежними. При закрытии, скрытии окна или смене сравнения копия исчезает,
не сохраняется как дубль и не экспортируется. Нет кнопки — нет правки.

**Español.** Revela los lados de una comparación de la misma línea y revisa la
prosodia. Si aparecen los controles para un silencio dentro de una palabra,
abre el original en la pausa o escucha la copia con una pausa más corta. El
reproductor separado de A/B no empieza solo. La copia temporal no cambia el
original, la pausa de la coma ni la toma elegida, y se descarta al cerrar o
cambiar de comparación. No se guarda ni se exporta.

**Français.** Révélez les côtés d’une comparaison de la même réplique et vérifiez
la prosodie. Si les commandes apparaissent pour un silence à l’intérieur d’un
mot, ouvrez l’original à la pause ou écoutez la copie avec une pause plus courte.
Le lecteur séparé du comparatif A/B ne démarre pas seul. La copie temporaire
ne modifie ni l’original, ni la pause de la virgule, ni la prise choisie. Elle est
abandonnée en fermant ou en changeant la comparaison, sans être enregistrée ni exportée.

**Português.** Revele os lados da comparação da mesma fala e verifique a prosódia.
Se os controles aparecerem para um silêncio dentro de uma palavra, abra o
original na pausa ou ouça a cópia com uma pausa mais curta. O reprodutor,
separado de A/B, não inicia sozinho. A cópia temporária não altera o original, a
pausa da vírgula ou a tomada escolhida. Ela é descartada ao fechar ou mudar a
comparação, sem ser salva nem exportada.

**简体中文。** 展开同一句台词的对比，然后检查韵律。若确认了词内停顿并显示控件，可定位到
原始录音的停顿，或试听缩短停顿的副本。独立播放器不会自动播放，也不会改变 A/B 对比。
临时副本只缩短词内的停顿，不改变原始录音、逗号处的停顿或所选录音。关闭或切换对比即丢弃
副本，不保存为新录音，也不导出。

## Authorization boundary

The comparison window hides side identities and quality summaries until the
person chooses to reveal the sides, then offers a separate check. You can
listen first, but the window does not verify that you played both takes.
The service independently verifies the live editor,
exact project revision, comparison and unchanged saved audio, but a comparison
receipt is not server evidence that a person listened or revealed the sides.
There is no direct MCP equivalent of this window-only check and no acoustic
result in proposal status.
Temporary copy creation and playback are also person-only. MCP cannot retrieve
the preview WAV, its private URL, or approve, apply, or export a copy.

## MCP request shape

Use the matching project revision and a block that advertises the mode. Send
the same `target` to preview and, if requested, to the existing request tool.
The request adds a new version-4 UUID in `request_id`. No `take`, `profile`,
file, editor token, or report is part of this handoff.

```json
{"pid":"book17","expected_revision":12,"target":{"mode":"prosody","bid":"b17"}}
```
