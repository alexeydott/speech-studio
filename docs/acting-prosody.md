# Checking pauses and intonation / Проверка пауз и интонации

[English](#english) · [Русский](#русский) · [Español](#español) · [Français](#français) · [Português](#português) · [简体中文](#简体中文)

## English

When a project is saved with audio, the recorded pause and available captions stay with the take. Import checks the file hash and audio header; playback decodes the whole recording. The private guide and local approval are not transferred.

A preset has no recorded voice sample for a voice-similarity check. If that check is on, the app offers suggestions only; it does not switch the check off. A long pause may require matching text from two different installed recognizers. If the normal checks cannot confirm it, no new take is published.

After you choose between takes, **Show post-choice evidence** lists the original pause, the requested duration, and what was measured before and after the adjustment. This changes that take only, not the block's pause settings. Export keeps the verified pause in the chosen take.

**Try a different pause with the same character.** In builds that offer this experiment, open the block’s delivery settings, choose the measured delivery profile and ask for relative pause suggestions. For a Russian Supertonic preset, a clean pause between two words can also offer **Try a longer pause in a new take**. This uses that character’s recording of the target sentence, not the speaker or timestamps of the example. Preview the plan and generate the new take, then compare it before choosing. Breaths and shorter pauses stay suggestions. There is no equivalent control for Mandarin or cloned voices on this route.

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

Если сохранить проект со звуком, записанная пауза и доступные субтитры остаются в дубле. При импорте проверяются хэш и заголовок файла, при прослушивании декодируется вся запись. Образец подачи и право подтвердить исполнение не переносятся.

У предустановленного голоса нет записи для проверки сходства тембра. Если эта проверка включена, приложение покажет только подсказки и не отключит проверку. Для длинной паузы может понадобиться подтверждение текста двумя разными установленными распознавателями. Если обычные проверки не прошли, новый дубль не появится.

После выбора между дублями нажмите **Показать измерения после выбора**. Вы увидите, какой была пауза, что запросили и что получилось до и после правки. Меняется только этот дубль, не настройки пауз блока. При экспорте проверенная пауза выбранного дубля сохраняется.

**Попробовать другую паузу, сохранив голос персонажа.** В сборках с этой функцией откройте подачу блока, выберите манеру, измеренную по записи, и нажмите «Предложить паузы». Для русского текста и встроенного голоса Supertonic у чистой паузы между словами может появиться кнопка «Попробовать более длинную паузу в новом дубле». За основу берётся сама реплика персонажа, а не голос или таймкоды из примера. Посмотрите план, создайте новый дубль и сравните его перед выбором. Паузы с дыханием и сокращения остаются подсказками. Для китайского текста и клонированных голосов такой пробы здесь нет.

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

Al guardar el proyecto con audio se conservan la pausa grabada y los subtítulos disponibles. Al importar se comprueban el hash y la cabecera; al reproducir se decodifica toda la toma. No se transfieren la grabación guía ni la autorización local.

Una voz predefinida no tiene audio de referencia para comprobar su parecido. Si esa comprobación está activada, solo verás sugerencias; la aplicación no la desactiva. Para una pausa larga puede ser necesario que dos reconocedores distintos ya instalados confirmen el texto. Si la comprobación habitual no pasa, no se guarda una toma nueva.

Después de elegir entre las tomas, abre las mediciones para ver la pausa original, la duración solicitada y la pausa real antes y después del ajuste. Solo cambia esa toma, no los ajustes de pausas del bloque. La exportación conserva la pausa comprobada de la toma elegida.

**Probar otra pausa sin cambiar la voz del personaje.** En las versiones que ofrecen esta prueba, abre los ajustes de interpretación del bloque, elige el perfil medido y solicita sugerencias de pausas. Con texto ruso y una voz predefinida de Supertonic, un silencio limpio entre palabras puede ofrecer **Probar una pausa más larga en una toma nueva**. Se usa la frase del personaje, no la voz ni los tiempos del ejemplo. Revisa el plan, genera la toma y compárala antes de elegir. Las respiraciones y las pausas más cortas siguen siendo sugerencias. Esta prueba no se ofrece para mandarín ni para voces clonadas.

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

Si le projet est enregistré avec l’audio, la pause enregistrée et les sous-titres disponibles sont conservés. À l’importation, l’empreinte et l’en-tête sont vérifiés ; la lecture décode la prise entière. L’enregistrement guide et l’autorisation locale ne sont pas transférés.

Une voix prédéfinie ne fournit pas d’enregistrement pour vérifier la ressemblance. Si cette vérification est activée, seules des suggestions sont proposées, sans la désactiver. Une longue pause peut nécessiter que deux reconnaisseurs différents déjà installés confirment le texte. Si les vérifications habituelles échouent, aucune nouvelle prise n’est enregistrée.

Après avoir choisi entre les prises, affichez les mesures pour voir la pause initiale, la durée demandée et les durées réellement mesurées avant et après ajustement. Seule cette prise change, pas les réglages de pauses du bloc. L’export conserve la pause vérifiée dans la prise choisie.

**Essayer une autre pause avec la même voix.** Si cette option est disponible, ouvrez les réglages d’interprétation du bloc, sélectionnez le profil mesuré et demandez des suggestions de pauses. Pour un texte russe et une voix prédéfinie de Supertonic, un silence net entre deux mots peut proposer **Essayer une pause plus longue dans une nouvelle prise**. Le point de départ est la phrase du personnage, ni la voix ni les repères temporels de l’exemple. Vérifiez le plan, générez la prise puis comparez-la avant de choisir. Les respirations et les pauses plus courtes restent des suggestions. Cet essai n’est pas proposé pour le mandarin ni pour les voix clonées.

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

Ao salvar o projeto com áudio, a pausa gravada e as legendas disponíveis ficam na tomada. A importação verifica o hash e o cabeçalho; a reprodução decodifica toda a gravação. A gravação de referência e a autorização local não são transferidas.

Uma voz predefinida não tem uma gravação de referência para verificar a semelhança vocal. Com essa verificação ativada, o aplicativo oferece apenas sugestões, sem desativá-la. Uma pausa longa pode precisar da confirmação do texto por dois reconhecedores diferentes já instalados. Se as verificações normais falharem, nenhuma nova tomada será salva.

Depois de escolher entre as tomadas, abra as medições para ver a pausa original, a duração solicitada e as durações medidas antes e depois do ajuste. Só essa tomada muda, não os ajustes de pausas do bloco. A exportação preserva a pausa verificada na tomada escolhida.

**Experimentar outra pausa com a mesma voz.** Nas versões que oferecem esse teste, abra os ajustes de interpretação do bloco, escolha o perfil medido e peça sugestões de pausas. Para texto em russo com uma voz predefinida do Supertonic, um silêncio limpo entre duas palavras pode oferecer **Experimentar uma pausa maior em uma nova tomada**. A referência é a frase do próprio personagem, não a voz nem os tempos da gravação de exemplo. Confira o plano, gere a tomada e compare antes de escolher. Respirações e pausas mais curtas continuam apenas como sugestões. Este teste não está disponível para mandarim nem para vozes clonadas.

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

保存包含音频的项目时，录制的停顿和可用字幕会保留在片段中。导入时检查文件哈希值与音频头，播放时解码完整录音。示范录音与原设备上的确认权限不会转移。

预置声音没有可用于音色相似度检查的参考录音。启用这项检查时，应用只提供建议，不会将其关闭。较长的停顿可能需要两个不同的已安装识别器确认文本。常规检查未通过时，不会保存新的试录。

选好试录后，查看选择后的测量结果，可以看到原有停顿、所需时长，以及调整前后的实测停顿。修改只影响这一条试录，不会更改文本块的停顿设置。导出时会保留所选试录中已经核实的停顿。

**用同一角色的声音尝试不同的停顿。** 在提供此试用功能的版本中，打开文本块的演绎设置，选择从录音测得的演绎配置，再请求停顿建议。使用 Supertonic 预置声音朗读俄语时，如果两个词之间有干净的静音，界面可能会显示“在新试录中试用更长的停顿”。它以角色朗读目标句子的录音为依据，不会沿用示例说话人的音色或时间点。先预览方案、生成试录并对比试听，再决定是否选用。含有呼吸声的片段和缩短停顿仍仅供参考。此试用方式不支持普通话或克隆声音。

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

A project package that includes audio also keeps the recorded target pause and
its target-only captions, so the take can still be heard, compared and exported
after import. Import checks the exact audio bytes and their format and duration.
It does not import the private guide, the original machine's verification, or
permission to approve, re-create, or change the performance. A changed file is
reported rather than silently shortened. Older packages without these captions
can still play the complete verified archive member.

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
