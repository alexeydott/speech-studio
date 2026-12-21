# Herramientas de Speech Studio: por dónde empezar

[English](INDEX-en.md) · [Русский](INDEX-ru.md) · Español · [Français](INDEX-fr.md) · [Português](INDEX-pt.md) · [简体中文](INDEX-zh.md)

Busca la tarea y sigue los pasos del editor o la vía MCP que aparece debajo. Esta guía breve no traduce cada parámetro: `tools/list` devuelve los esquemas exactos de la versión instalada. No traduzcas los nombres de las herramientas. Para leer las instrucciones completas en MCP, pasa a `studio_guide` el tema del encabezado, por ejemplo `{"topic":"higgs-lora"}`. Junto a cada enlace se indica el idioma del original.

[Todas las funciones de Speech Studio y la transferencia rápida de timbre](../../README.es.md)

[Cómo comparar las tomas de transferencia de voz](../VOICE-TRANSFER-ES.md)

## Crear y probar un modelo de voz Higgs propio · `higgs-lora`

En **Ajustes → Modelos → Voz · TTS**, instala una base Higgs, elige la LoRA local y asigna un nombre nuevo al modelo resultante. La fusión no cambia el modelo activo. Espera a que termine, selecciona el resultado y prueba una frase nueva. La selección afecta a todos los trabajos Higgs; después de una prueba temporal, restaura el modelo anterior.

**MCP:** `higgs_lora_merge` inicia la fusión en CPU. Espera con `studio_wait` y comprueba el resultado con `job_get`. Si te han pedido cambiar el modelo, usa `settings_get` / `settings_set` con la **carpeta** de salida, no con el archivo GGUF.

[Guía detallada (inglés)](../CUSTOM-VOICE-LORA.md)

## Indicar expresión, pausas o ritmo · `tags`

En un bloque de locución, abre la ventana de indicaciones de lectura y selecciona las palabras. Comprueba qué etiquetas admite la voz con ese motor: una etiqueta de otro motor podría ignorarse o leerse en voz alta. Genera otra toma y conserva la anterior para compararlas.

**MCP:** Consulta `engine_tags` para el motor elegido antes de proponer una etiqueta. Una indicación sobre la interpretación no sustituye el texto hablado.

[Guía detallada (inglés)](../mcp-skill.md#speech-voicing)

## Escribir y narrar un pódcast · `podcast`

En el modo de locución, elige un pódcast, indica tema, idioma y participantes, o pega un diálogo con una línea `Nombre: texto` por turno. Revisa el guion y asigna una voz de la biblioteca a cada participante antes de narrarlo.

**MCP:** `podcast_write` pide al director que cree un proyecto. Revisa las intervenciones y el reparto antes de iniciar la síntesis; las acotaciones no forman parte del diálogo hablado.

[Guía detallada (inglés)](../mcp-skill.md#speech-voicing)

## Crear un audiolibro con capítulos seleccionados · `audiobook`

Importa el libro en el modo de locución. Revisa sus capítulos, excluye las páginas preliminares que sobren y comprueba las intervenciones y voces del narrador y los personajes. Escucha las transiciones antes de exportar. Elige M4B para mantener los capítulos.

**MCP:** `book_preview` enumera los capítulos; `project_create_from_book` importa los elegidos. `project_cast_characters` separa las intervenciones de un capítulo; comprueba que conserve el texto. Tras la síntesis usa `project_export`.

[Guía detallada (inglés)](../USER-GUIDE.md#an-audiobook-from-a-text-file)

## Comparar tomas guardadas con Jev · `jev-clone-selection`

En la revisión del director de un proyecto, compara tomas del mismo bloque y texto. Escucha el acento y la claridad. No es la comparación de transferencia rápida de la biblioteca de voces. Jev escucha como máximo los primeros 24 segundos: si no hay pruebas suficientes, escucha las tomas, no declares ganadora.

**MCP:** Usa el prompt `select_cloned_take_with_jev` o evalúa cada toma con `block_director_pronunciation`. La opción predeterminada es recomendar. Solo se activa una toma si el autor delega expresamente la decisión y la comparación la respalda.

[Guía detallada (inglés)](../mcp-skill.md#let-jev-select-a-cloned-take)

## Probar un acento ruso o la lectura de un carácter mandarín · `stress-audition`

Parte de un bloque guardado con una toma. Para ruso, abre la prueba de acentuación en la vista de cómo se leerá el bloque y elige la aparición exacta y la vocal. Para mandarín en una versión compatible de Drama 3 para Windows, abre el editor de pronunciación, selecciona un carácter e introduce una sílaba con tono del 1 al 5, como `hang2` en 银行. Revisa la entrada del motor y escucha la prueba aparte. Solo el autor la adopta; el texto original no cambia.

**MCP:** Lee `block_stress_words` y prepara `block_stress_agent_preview`. Cuando el autor autorice la petición correspondiente en el editor, usa `block_stress_agent_render` y `block_stress_agent_status`. El reconocimiento no verifica acentos ni tonos.

[Guía detallada (inglés)](../STRESS-AUDITION.md)

## Anotar una palabra rusa con IPA · `ipa-annotations`

En el editor de pronunciación selecciona la aparición íntegra de la palabra. Con un perfil compatible, escribe el IPA o solicita una transcripción. Revisa el borrador antes de guardar la nota. Para oírla, realiza una prueba aparte si está disponible. La síntesis normal no usa las notas; tras editar el texto puede ser necesario volver a vincular la palabra.

**MCP:** `block_ipa_suggest_request` solicita ayuda para la selección exacta. Tras la autorización en el editor, `block_ipa_suggest_generate` y `block_ipa_suggest_status` devuelven sugerencias. No guardan notas ni sintetizan audio.

[Guía detallada (inglés)](../IPA-ANNOTATIONS.md)

## Averiguar por qué una palabra rusa suena mal · `russian-voiceover`

Compara la grafía original, la vista de cómo se leerá el bloque y el audio. Si falla la preparación, corrige la regla del diccionario o el acento pertinente. Si la entrada es correcta pero el sonido no, prueba solo esa aparición. En «Хло́пок рос на поле», una prueba con `ˈxlopək` ayudó en Drama 3; no es una sustitución universal.

**MCP:** `text_prepare` muestra la preparación actual; `project_quality` informa de comprobaciones, no determina el acento. Una sigla bien reconocida o un indicador verde no demuestra la pronunciación deseada. Escucha antes de elegir.

[Guía detallada (ruso)](../RUSSIAN-VOICEOVER-FAQ.md)
