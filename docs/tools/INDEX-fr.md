# Outils de Speech Studio : par où commencer

[English](INDEX-en.md) · [Русский](INDEX-ru.md) · [Español](INDEX-es.md) · Français · [Português](INDEX-pt.md) · [简体中文](INDEX-zh.md)

Repérez la tâche, puis suivez les étapes dans l’éditeur ou la procédure MCP. Ce guide pratique ne traduit pas tous les paramètres : `tools/list` fournit les schémas exacts de la version installée. Ne traduisez pas les identifiants. Pour les instructions MCP détaillées, appelez `studio_guide` avec la rubrique indiquée dans le titre, par exemple `{"topic":"higgs-lora"}`. La langue de la documentation complète est indiquée à chaque lien.

[Toutes les fonctions de Speech Studio et le transfert rapide de timbre](../../README.fr.md)

[Comment comparer les prises du transfert de voix](../VOICE-TRANSFER-FR.md)

## Créer et tester son propre modèle de voix Higgs · `higgs-lora`

Dans **Paramètres → Modèles → Voix · TTS**, installez une base Higgs, choisissez la LoRA locale et donnez un nouveau nom au résultat. La fusion ne change pas le modèle actif. Attendez qu’elle réussisse, sélectionnez le résultat puis testez une nouvelle phrase. Ce choix vaut pour toutes les tâches Higgs ; après un essai temporaire, rétablissez le modèle précédent.

**MCP:** `higgs_lora_merge` lance la fusion sur le processeur. Attendez avec `studio_wait`, vérifiez le résultat avec `job_get`. Si le changement a été demandé, utilisez `settings_get` / `settings_set` avec le **dossier** de sortie, pas le fichier GGUF.

[Guide détaillé (anglais)](../CUSTOM-VOICE-LORA.md)

## Indiquer le jeu, les pauses ou le débit · `tags`

Dans un bloc de parole, ouvrez l’éditeur des indications de lecture et sélectionnez les mots concernés. Vérifiez les balises du moteur et de la voix choisis : une balise propre à un autre moteur peut être ignorée ou lue à haute voix. Produisez une nouvelle prise et gardez l’ancienne pour les comparer.

**MCP:** Consultez `engine_tags` pour le moteur choisi avant de proposer une balise. Une indication de jeu ne remplace pas le texte à prononcer.

[Guide détaillé (anglais)](../mcp-skill.md#speech-voicing)

## Écrire et enregistrer un podcast · `podcast`

En mode parole, choisissez un podcast, précisez le sujet, la langue et les intervenants, ou collez un dialogue avec une ligne `Nom: texte` par réplique. Relisez le scénario et attribuez une voix de la bibliothèque à chaque intervenant avant la synthèse.

**MCP:** `podcast_write` demande au directeur de créer un projet. Vérifiez les répliques et la distribution avant de lancer la synthèse ; gardez les indications de jeu hors du texte prononcé.

[Guide détaillé (anglais)](../mcp-skill.md#speech-voicing)

## Produire un livre audio à partir de chapitres choisis · `audiobook`

Importez le livre en mode parole. Parcourez les chapitres, excluez les pages liminaires inutiles et vérifiez les passages et les voix du narrateur et des personnages. Écoutez les raccords avant d’exporter. Choisissez M4B pour conserver les chapitres.

**MCP:** `book_preview` liste les chapitres et `project_create_from_book` importe votre sélection. `project_cast_characters` répartit les répliques d’un chapitre ; vérifiez que le texte d’origine est intact. Après la synthèse, utilisez `project_export`.

[Guide détaillé (anglais)](../USER-GUIDE.md#an-audiobook-from-a-text-file)

## Comparer des prises enregistrées avec Jev · `jev-clone-selection`

Dans la révision du directeur du projet, comparez des prises du même bloc et du même texte. Écoutez la clarté et l’accent. Il ne s’agit pas de la comparaison du transfert rapide dans la bibliothèque de voix. Jev n’écoute que les 24 premières secondes au maximum ; si les éléments manquent, écoutez les prises au lieu de proclamer un vainqueur.

**MCP:** Utilisez le prompt `select_cloned_take_with_jev` ou évaluez chaque prise avec `block_director_pronunciation`. Une recommandation est fournie par défaut. L’activation exige une délégation explicite de l’auteur et une comparaison concluante.

[Guide détaillé (anglais)](../mcp-skill.md#let-jev-select-a-cloned-take)

## Essayer un accent tonique russe ou la lecture d’un caractère mandarin · `stress-audition`

Partez d’un bloc enregistré avec une prise. En russe, ouvrez l’essai d’accentuation dans l’aperçu de lecture du bloc, puis choisissez l’occurrence et la voyelle. En mandarin, avec une version Windows compatible de Drama 3, ouvrez l’éditeur de prononciation, sélectionnez un caractère et saisissez une syllabe suivie du ton de 1 à 5, par exemple `hang2` dans 银行. Inspectez l’entrée du moteur et écoutez l’essai séparément. Seul l’auteur le retient ; le texte source reste intact.

**MCP:** Lisez `block_stress_words`, puis préparez `block_stress_agent_preview`. Après accord de l’auteur pour la requête correspondante dans l’éditeur, utilisez `block_stress_agent_render` et `block_stress_agent_status`. La reconnaissance ne vérifie ni l’accent tonique ni les tons.

[Guide détaillé (anglais)](../STRESS-AUDITION.md)

## Annoter un mot russe en API (IPA) · `ipa-annotations`

Dans l’éditeur de prononciation, sélectionnez l’occurrence entière du mot. Avec un profil compatible, saisissez la transcription ou demandez une suggestion. Relisez le brouillon avant d’enregistrer la note ; pour l’entendre, lancez un essai distinct s’il est disponible. La synthèse ordinaire n’utilise pas les notes. Un texte modifié peut nécessiter un nouvel ancrage.

**MCP:** `block_ipa_suggest_request` demande de l’aide sur la sélection exacte. Après autorisation dans l’éditeur, `block_ipa_suggest_generate` et `block_ipa_suggest_status` renvoient des propositions. Ces outils n’enregistrent aucune note et ne produisent pas de son.

[Guide détaillé (anglais)](../IPA-ANNOTATIONS.md)

## Localiser une erreur de prononciation russe · `russian-voiceover`

Comparez l’orthographe source, l’aperçu de lecture et l’enregistrement. Si la préparation est erronée, corrigez la règle de dictionnaire ou l’accent concerné. Si l’entrée est juste mais pas le son, essayez seulement l’occurrence en cause. Dans «Хло́пок рос на поле», un essai `ˈxlopək` a aidé avec Drama 3 ; ce n’est pas une règle générale.

**MCP:** `text_prepare` affiche la préparation actuelle ; `project_quality` signale les contrôles effectués mais ne juge pas l’accent tonique. Un sigle reconnu ou un voyant vert ne garantit pas la prononciation voulue. Écoutez avant de choisir.

[Guide détaillé (russe)](../RUSSIAN-VOICEOVER-FAQ.md)
