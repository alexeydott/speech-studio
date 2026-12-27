# Transferencia rápida de voz

[English](VOICE-TRANSFER.md) · [Русский](VOICE-TRANSFER-RU.md) · [Español](VOICE-TRANSFER-ES.md) · [Français](VOICE-TRANSFER-FR.md) · [Português](VOICE-TRANSFER-PT.md) · [中文](VOICE-TRANSFER-ZH.md)

En **Voces**, abra **Transferencia rápida de voz** en la ficha de una voz o de una variante para la que tenga permiso de uso. El resultado no es un modelo entrenado ni una conversión de la grabación completa: es una nueva muestra que podrá usar como referencia. La voz original no se modifica.

Pulse **Ayuda de transferencia** en la ventana de transferencia o elija **Ayuda → Transferencia rápida de voz**. El artículo completo se abre sin conexión en Ayuda; la ventana de transferencia sigue abierta y no se envían ni audio ni texto.

## Preparar dos tomas que se puedan comparar

1. **Escuche el fragmento original.** Debe contener una sola voz y terminar en una palabra completa. Ajuste ambos límites en segundos desde el inicio de la grabación y pulse **Preparar fragmento**. Respete el límite indicado por el motor (normalmente 12 s; 10 s con el adaptador ruso de Qwen). En el campo superior escriba *exactamente lo que se oye*, en el idioma original.
2. Elija un motor instalado y el **Idioma de la voz clonada**. En **Texto para locutar** escriba lo que debe decir la nueva voz en ese idioma. Este texto no es la transcripción de arriba. La selección de idioma no fuerza la pronunciación: por ejemplo, Higgs, Drama 3 y Fish S2 Pro infieren el idioma a partir del texto. Conserve el mismo texto para comparar las tomas.
3. El asistente es opcional. Puede traducir la transcripción o proponer puntuación para el texto de destino. Revise nombres, números y sentido antes de usar el borrador. Si utiliza un servicio externo, compruebe el destinatario y el texto antes de autorizar el envío. Recibirá ese texto, el idioma, la duración y el límite de caracteres, no el audio ni el vector de la voz. **Agente (MCP)** no está disponible como proveedor del asistente en este diálogo: su cola compartida no puede limitar la entrega al agente autorizado. Las herramientas de transferencia por MCP siguen disponibles. Puede escribir el texto a mano o usar un modelo local.
4. Genere primero una toma con **Audio con transcripción**. Si el motor ofrece **Solo audio**, genere otra: las dos leen el mismo texto de destino; cambia únicamente si el motor recibe las palabras del fragmento de referencia. Para probar el efecto del modo mantenga el mismo motor con los mismos ajustes, fragmento, texto y semilla. Para probar la variación entre tomas mantenga el modo y marque **Nueva semilla**. La misma semilla en motores distintos no implica una ejecución equivalente.

**Compatibilidad.** Qwen3-TTS, Higgs y VoxCPM2 admiten ambos modos; Audio8, Drama 3 y Fish Audio S2 Pro requieren la transcripción. Compruebe siempre las opciones devueltas. Para el ruso, si está instalado, seleccione `qwen3-tts-ru` también al preparar el fragmento: admite `+` antes de la vocal o U+0301 después de ella. En los demás motores no presuponga que se acepta esa notación.

## Escuchar antes de guardar

Abra **Comparación a ciegas**: el original está identificado y las tomas aparecen con letras en orden aleatorio. Con una sola toma puede compararla con el original; para comparar dos ajustes necesita dos tomas. Escuche primero el timbre y el registro; después, las palabras, el ritmo, las pausas y el acento. Si no conoce el idioma, no dé por correctos los tonos o el acento. **Mostrar tomas y mediciones** revela el motor, el modo y la semilla. Con dos o más tomas, se avisa si las semillas, los motores o los ajustes son distintos, o si no se pudieron verificar los ajustes. En la comparación a ciegas solo se avisa al revelar los detalles. Puede elegir por oído, pero no atribuir la diferencia solo al modo de referencia.

- **Duración y silencio interior:** segundos de audio y suma de pausas interiores de al menos 200 ms, sin el silencio inicial o final. No indican dónde debían ir las pausas.
- **Altura:** mediana en Hz, intervalo entre los percentiles 10 y 90 en semitonos y proporción de cuadros activos con altura estimada. Con poca cobertura, la comparación de alturas es débil.
- **WeSpeaker:** similitud coseno de representaciones del hablante entre cada toma y el mismo original. No es un porcentaje, un veredicto de identidad ni una nota de pronunciación. Una medición ausente no vale cero y no impide escuchar.

**Elegir toma** selecciona; no guarda. Solo **Guardar en la biblioteca** conserva la toma con un nombre nuevo, como variante del original o como voz independiente. Antes de narrar un capítulo, pruebe una segunda frase que no haya usado en la comparación. Una toma temporal no es una voz guardada. Guarde la elegida antes de cambiar el fragmento o los textos o de salir de la aplicación.

**¿Una toma de 14,6 s con una referencia de 12 s?** El límite es para el fragmento de entrada, no para la duración de la síntesis. Puede guardar la toma larga. Si luego la utiliza como referencia, prepare una frase completa más corta. Si no hay tiempos por palabra, escuche el recorte y transcriba solo lo que se oye, no los 14,6 s completos. También puede generar una frase de destino más corta.

**Al volver a abrir.** Mientras la aplicación sigue abierta, puede recuperar una comparación reciente de la misma revisión del original: fragmento, transcripción corregida, idioma y texto de destino, tomas comparables y selección. Esta ventana guarda hasta ocho borradores recientes durante una hora desde la última actualización. **Empezar de nuevo** y el guardado correcto borran el borrador. Al volver, se comprueba si existen las tomas; si falta la elegida, no se selecciona otra. Un original modificado no hereda las tomas anteriores. Para conservar una voz al reiniciar, guárdela en la biblioteca. Cada toma corresponde a un intento; si falla, puede repetirlo, pero no se elige ni guarda otra toma en su lugar. Una semilla fija no garantiza archivos idénticos en todos los motores.

## Para agentes (MCP)

1. Consulte `studio_status` y `voices_list`. Use `voice_transfer_reference` con el nombre exacto. Compruebe los motores disponibles, `requires_text`, los límites y el ID del fragmento; escúchelo con `voice_transfer_sample`.
2. `voice_transfer_suggest` es opcional: `draft` recibe `reference_text`, `phrase` recibe `text`. Compruebe `assistant.ready` y use `assistant.revision`. Solo envíe `confirm_send:true` con permiso para ese destinatario y ese texto. Revise la sugerencia; no se aplica sola. Para cancelar, pase el `job_id` a `job_cancel`. El estudio deja de esperar y no reenvía la solicitud. No puede retirar texto ya enviado ni garantizar que el servicio lo deje de procesar.
3. Llame a `voice_transfer` con `reference_id`, `source`, `engine`, `lang`, `text`, `seed` y `reference_mode`. Para `with_transcript` incluya `reference_text`; para `audio_only`, omítalo. Tras una sugerencia o síntesis, espere con `studio_wait` y verifique el resultado. Reproduzca cada ID generado con `voice_transfer_sample`.
4. Solo después de que la persona elija una toma concreta, use `voice_transfer_keep` con ese ID, un nombre libre y `selected_by_user:true`. Añada `variant` para agruparla. No guarde el ID del original ni el mejor valor de WeSpeaker.
