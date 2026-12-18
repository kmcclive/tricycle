//! English/French labels for the desktop shell.
//!
//! The canonical strings live in `tricycle_core::i18n`; this module only adds
//! the handful of shell-specific strings that the core table does not cover
//! (empty states, hints, placeholders …) and falls back to the core
//! translation when a key exists there.

pub use tricycle_core::i18n::Language;

use tricycle_core::i18n::translate;

/// Translate a shell message for `lang`.
pub fn t(lang: Language, msg: Msg) -> &'static str {
    msg.tr(lang)
}

macro_rules! messages {
    ($($variant:ident => $en:literal, $fr:literal;)*) => {
        /// Every user-visible string in the desktop shell.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[allow(dead_code)]
        pub enum Msg {
            $($variant),*
        }

        impl Msg {
            pub fn en(self) -> &'static str {
                match self {
                    $(Msg::$variant => $en,)*
                }
            }

            pub fn fr(self) -> &'static str {
                match self {
                    $(Msg::$variant => $fr,)*
                }
            }

            /// Translate through `tricycle-core` first, then fall back to the
            /// shell-local table.
            pub fn tr(self, lang: Language) -> &'static str {
                if let Some(text) = translate(lang, self.en()) {
                    return text;
                }
                match lang {
                    Language::English => self.en(),
                    Language::French => self.fr(),
                }
            }
        }
    };
}

messages! {
    AppName => "Tricycle", "Tricycle";
    Language => "Language", "Langue";
    Source => "Source", "Source";
    SourcePathPlaceholder => "Path to a video file…", "Chemin d'un fichier vidéo…";
    OpenSource => "Open Source", "Ouvrir la source";
    NoSource => "No source selected.", "Aucune source sélectionnée.";
    FileNotFound => "File not found.", "Fichier introuvable.";
    PathNotFound => "Path not found:", "Chemin introuvable :";
    SourceKindFile => "File", "Fichier";
    SourceKindFolder => "Folder", "Dossier";
    SourceKindPattern => "Pattern", "Modèle";
    SourceKindDvd => "DVD", "DVD";
    SourceKindBluRay => "Blu-ray", "Blu-ray";
    FilesFound => "Media files", "Fichiers média";
    TitlesFound => "Titles", "Titres";
    Title => "Title", "Titre";
    TitleFiles => "Files", "Fichiers";
    Chapters => "Chapters", "Chapitres";
    ProbedFile => "Probed file", "Fichier analysé";
    StatusNoMediaFiles => "No media files found.", "Aucun fichier média trouvé.";
    StatusNoTitles => "No titles found on this disc.", "Aucun titre trouvé sur ce disque.";
    TitleNoFiles => "This title has no files.", "Ce titre ne contient aucun fichier.";
    Probing => "Probing media…", "Analyse du média…";
    Duration => "Duration", "Durée";
    Resolution => "Resolution", "Résolution";
    VideoLabel => "Video", "Vidéo";
    AudioLabel => "Audio", "Audio";
    Container => "Container", "Conteneur";
    Size => "Size", "Taille";
    Settings => "Settings", "Paramètres";
    VideoCodec => "Video Codec", "Codec vidéo";
    Quality => "Quality", "Qualité";
    BitrateLimit => "Bitrate Limit", "Limite de débit";
    ResolutionLabel => "Resolution", "Résolution";
    Crop => "Crop", "Recadrage";
    Denoise => "Denoise", "Débruitage";
    ToneMap => "Tone Map", "Mappage tonal";
    HardwareAcceleration => "Hardware Acceleration", "Accélération matérielle";
    Subtitles => "Subtitles", "Sous-titres";
    AudioCodec => "Audio", "Audio";
    AudioCopy => "Copy audio", "Copier l'audio";
    AudioMixdown => "Mixdown", "Mixage";
    TrimStart => "Start Time (s)", "Heure de début (s)";
    TrimEnd => "End Time (s)", "Heure de fin (s)";
    Tags => "Tags", "Étiquettes";
    TagsPlaceholder => "title=…, artist=…", "title=…, artist=…";
    QueueTitle => "Queue", "File d'attente";
    AddToQueue => "Add to Queue", "Ajouter à la file d'attente";
    Start => "Start", "Démarrer";
    Stop => "Stop", "Arrêter";
    Remove => "Remove", "Supprimer";
    Retry => "Retry", "Réessayer";
    QueueEmpty => "Queue is empty.", "La file d'attente est vide.";
    OverallProgress => "Overall progress", "Progression globale";
    PortableMode => "Portable Mode", "Mode portable";
    SettingsPath => "Settings", "Paramètres";
    StatusReady => "Ready.", "Prêt.";
    StatusNeedSource => "Open a source file first.", "Ouvrez d'abord un fichier source.";
    StatusProbeFailed => "Could not inspect the source.", "Impossible d'analyser la source.";
    StatusAddedToQueue => "Job added to the queue.", "Tâche ajoutée à la file.";
    StatusQueueEmpty => "Nothing to start.", "Rien à démarrer.";
    StatusStarted => "Transcoding…", "Transcodage…";
    StatusStopped => "Stopped.", "Arrêté.";
    StatusFinished => "Queue finished.", "File d'attente terminée.";
    StatusJobDone => "Job finished.", "Tâche terminée.";
    Auto => "Auto", "Auto";
    Off => "Off", "Désactivé";
    On => "On", "Activé";
    None => "None", "Aucun";
    Queued => "Queued", "En attente";
    Running => "Running", "En cours";
    Completed => "Completed", "Terminé";
    Failed => "Failed", "Échec";
    Cancelled => "Cancelled", "Annulé";
    Detected => "Detected", "Détecté";
    CropDetecting => "Detecting black bars…", "Détection des bandes noires…";
    CropDetected => "Auto crop detected.", "Recadrage automatique détecté.";
    CropDetectFailed => "Crop detection found nothing; keeping Auto.", "Aucun recadrage détecté ; Auto conservé.";
    Unavailable => "unavailable", "indisponible";
    DetectingEncoders => "Detecting encoders…", "Détection des encodeurs…";
    EncoderDetectionUnavailable => "Encoder detection unavailable:", "Détection des encodeurs indisponible :";
}
