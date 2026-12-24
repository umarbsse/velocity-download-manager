//! vdmcore's own user-facing text: the tray menu, Windows notifications and
//! virus-scan notes. The language is the `language` setting shared with the
//! UI; empty means the Windows display language. Translations are
//! machine-assisted and marked for review (see FEATURE_MATRIX U14).
//! Errors returned over IPC stay in English.

use std::sync::RwLock;

/// Codes accepted in the `language` setting ("" = Windows language).
pub const LANGUAGES: &[&str] = &[
    "", "en", "de", "es", "fr", "pt-BR", "ar", "zh-Hans", "ru", "ur",
];

/// A built-in language, or the code of one the user added (`it`, `sr-Latn`, …).
pub fn valid_code(code: &str) -> bool {
    LANGUAGES.contains(&code)
        || (code.len() <= 35
            && code.split('-').enumerate().all(|(i, p)| {
                (1..=8).contains(&p.len())
                    && p.bytes().all(|b| b.is_ascii_alphanumeric())
                    && (i > 0 || (p.len() >= 2 && p.bytes().all(|b| b.is_ascii_alphabetic())))
            }))
}

static CURRENT: RwLock<&'static str> = RwLock::new("en");

/// Keys, then one column per language in this order.
const ORDER: &[&str] = &["en", "de", "es", "fr", "pt-BR", "ar", "zh-Hans", "ru", "ur"];

#[rustfmt::skip]
const TEXTS: &[(&str, [&str; 9])] = &[
    ("tray_open", ["Open Velocity", "Velocity öffnen", "Abrir Velocity", "Ouvrir Velocity", "Abrir o Velocity", "فتح Velocity", "打开 Velocity", "Открыть Velocity", "Velocity کھولیں"]),
    ("tray_pause_all", ["Pause all", "Alle anhalten", "Pausar todo", "Tout suspendre", "Pausar tudo", "إيقاف الكل مؤقتًا", "全部暂停", "Приостановить все", "سب روکیں"]),
    ("tray_resume_all", ["Resume all", "Alle fortsetzen", "Reanudar todo", "Tout reprendre", "Retomar tudo", "استئناف الكل", "全部继续", "Продолжить все", "سب جاری رکھیں"]),
    ("tray_exit", ["Exit", "Beenden", "Salir", "Quitter", "Sair", "خروج", "退出", "Выход", "باہر نکلیں"]),
    ("download_complete", ["Download complete", "Download abgeschlossen", "Descarga completada", "Téléchargement terminé", "Download concluído", "اكتمل التنزيل", "下载完成", "Загрузка завершена", "ڈاؤن لوڈ مکمل"]),
    ("scan_warning", ["Virus scan warning", "Virenscan-Warnung", "Aviso del análisis antivirus", "Alerte de l'analyse antivirus", "Aviso da verificação de vírus", "تحذير فحص الفيروسات", "病毒扫描警告", "Предупреждение антивируса", "وائرس اسکین انتباہ"]),
    ("scan_flagged", ["Virus scan: the scanner reported a problem with this file (exit code {0}). Do not open it until you have checked it.", "Virenscan: Der Scanner hat ein Problem mit dieser Datei gemeldet (Exitcode {0}). Öffnen Sie sie erst, wenn Sie sie geprüft haben.", "Análisis antivirus: el programa informó de un problema con este archivo (código de salida {0}). No lo abra hasta haberlo comprobado.", "Analyse antivirus : l'analyseur a signalé un problème avec ce fichier (code de sortie {0}). Ne l'ouvrez pas avant de l'avoir vérifié.", "Verificação de vírus: o programa relatou um problema com este arquivo (código de saída {0}). Não o abra até verificá-lo.", "فحص الفيروسات: أبلغ برنامج الفحص عن مشكلة في هذا الملف (رمز الخروج {0}). لا تفتحه حتى تتحقق منه.", "病毒扫描：扫描程序报告此文件有问题（退出代码 {0}）。在检查之前请勿打开。", "Проверка на вирусы: антивирус сообщил о проблеме с этим файлом (код выхода {0}). Не открывайте его, пока не проверите.", "وائرس اسکین: اسکینر نے اس فائل میں مسئلہ بتایا (ایگزٹ کوڈ {0})۔ جانچنے سے پہلے اسے نہ کھولیں۔"]),
    ("folder_waiting", ["Waiting for {0} to be available again; the download continues by itself.", "Warten, bis {0} wieder verfügbar ist; der Download wird dann von selbst fortgesetzt.", "Esperando a que {0} vuelva a estar disponible; la descarga continuará sola.", "En attente de la disponibilité de {0} ; le téléchargement reprendra tout seul.", "Aguardando {0} ficar disponível novamente; o download continuará sozinho.", "في انتظار توفر {0} مجددًا؛ سيستمر التنزيل تلقائيًا.", "正在等待 {0} 重新可用；下载将自动继续。", "Ожидание, пока {0} снова станет доступен; загрузка продолжится сама.", "{0} کے دوبارہ دستیاب ہونے کا انتظار ہے؛ ڈاؤن لوڈ خود جاری ہو جائے گا۔"]),
    ("scan_failed", ["Virus scan failed: {0}", "Virenscan fehlgeschlagen: {0}", "Error en el análisis antivirus: {0}", "Échec de l'analyse antivirus : {0}", "Falha na verificação de vírus: {0}", "فشل فحص الفيروسات: {0}", "病毒扫描失败：{0}", "Проверка на вирусы не удалась: {0}", "وائرس اسکین ناکام: {0}"]),
    ("quota_reached", ["Download quota reached", "Download-Kontingent erreicht", "Cuota de descarga alcanzada", "Quota de téléchargement atteint", "Cota de download atingida", "تم بلوغ حصة التنزيل", "已达到下载配额", "Достигнута квота загрузки", "ڈاؤن لوڈ کوٹا پورا ہو گیا"]),
    ("quota_body", ["Downloads continue automatically when the quota allows.", "Downloads werden automatisch fortgesetzt, sobald das Kontingent es erlaubt.", "Las descargas continúan automáticamente cuando la cuota lo permita.", "Les téléchargements reprennent automatiquement dès que le quota le permet.", "Os downloads continuam automaticamente quando a cota permitir.", "تستمر التنزيلات تلقائيًا عندما تسمح الحصة بذلك.", "配额允许时，下载会自动继续。", "Загрузки продолжатся автоматически, когда позволит квота.", "کوٹا اجازت دیتے ہی ڈاؤن لوڈ خود بخود جاری رہیں گے۔"]),
    ("update_title", ["Update available", "Update verfügbar", "Actualización disponible", "Mise à jour disponible", "Atualização disponível", "يتوفر تحديث", "有可用更新", "Доступно обновление", "اپ ڈیٹ دستیاب ہے"]),
    ("update_body", ["Velocity {0} is available. Open Options → Updates to install it.", "Velocity {0} ist verfügbar. Öffnen Sie Optionen → Updates, um es zu installieren.", "Velocity {0} está disponible. Abra Opciones → Actualizaciones para instalarla.", "Velocity {0} est disponible. Ouvrez Options → Mises à jour pour l'installer.", "O Velocity {0} está disponível. Abra Opções → Atualizações para instalá-lo.", "يتوفر Velocity {0}. افتح الخيارات ← التحديثات لتثبيته.", "Velocity {0} 已推出。打开“选项 → 更新”进行安装。", "Доступна Velocity {0}. Откройте Параметры → Обновления, чтобы установить её.", "Velocity {0} دستیاب ہے۔ انسٹال کرنے کے لیے اختیارات ← اپ ڈیٹس کھولیں۔"]),
    ("queue_done", ["Queue \"{0}\" has finished its downloads.", "Die Warteschlange „{0}“ hat ihre Downloads abgeschlossen.", "La cola «{0}» ha terminado sus descargas.", "La file « {0} » a terminé ses téléchargements.", "A fila \"{0}\" concluiu seus downloads.", "أنهت قائمة الانتظار \"{0}\" تنزيلاتها.", "队列“{0}”已完成下载。", "Очередь «{0}» завершила свои загрузки.", "قطار «{0}» نے اپنے ڈاؤن لوڈ مکمل کر لیے۔"]),
    ("download_done", ["\"{0}\" has been downloaded.", "„{0}“ wurde heruntergeladen.", "Se ha descargado «{0}».", "« {0} » a été téléchargé.", "\"{0}\" foi baixado.", "تم تنزيل \"{0}\".", "“{0}”已下载完成。", "Файл «{0}» загружен.", "«{0}» ڈاؤن لوڈ ہو گیا۔"]),
    ("dial_failed", ["Cannot connect", "Verbindung nicht möglich", "No se puede conectar", "Connexion impossible", "Não é possível conectar", "يتعذر الاتصال", "无法连接", "Не удаётся подключиться", "رابطہ نہیں ہو سکا"]),
    ("dial_failed_body", ["{0}: {1} Downloads wait until you resume them.", "{0}: {1} Downloads warten, bis Sie sie fortsetzen.", "{0}: {1} Las descargas esperan hasta que las reanude.", "{0} : {1} Les téléchargements attendent que vous les repreniez.", "{0}: {1} Os downloads aguardam até você retomá-los.", "{0}: {1} تنتظر التنزيلات حتى تستأنفها.", "{0}：{1} 下载将等待您继续。", "{0}: {1} Загрузки ждут, пока вы их не продолжите.", "{0}: {1} ڈاؤن لوڈ آپ کے جاری رکھنے تک منتظر رہیں گے۔"]),
    ("downloads_finished", ["Downloads finished", "Downloads abgeschlossen", "Descargas terminadas", "Téléchargements terminés", "Downloads concluídos", "انتهت التنزيلات", "下载已完成", "Загрузки завершены", "ڈاؤن لوڈ مکمل"]),
    ("closing", ["Velocity is closing", "Velocity wird beendet", "Velocity se está cerrando", "Velocity se ferme", "O Velocity está sendo fechado", "يتم إغلاق Velocity", "Velocity 正在关闭", "Velocity закрывается", "Velocity بند ہو رہا ہے"]),
    ("disconnected", ["Disconnected", "Verbindung getrennt", "Desconectado", "Déconnecté", "Desconectado", "تم قطع الاتصال", "已断开连接", "Отключено", "منقطع"]),
    ("disconnected_body", ["{0} {1} connection(s) closed.", "{0} {1} Verbindung(en) getrennt.", "{0} Se cerraron {1} conexiones.", "{0} {1} connexion(s) fermée(s).", "{0} {1} conexão(ões) encerrada(s).", "{0} تم إغلاق {1} من الاتصالات.", "{0} 已关闭 {1} 个连接。", "{0} Закрыто подключений: {1}.", "{0} {1} کنکشن بند ہوئے۔"]),
    ("shutdown_title", ["Shutting down in 60 seconds", "Herunterfahren in 60 Sekunden", "Apagado en 60 segundos", "Arrêt dans 60 secondes", "Desligando em 60 segundos", "إيقاف التشغيل خلال 60 ثانية", "60 秒后关机", "Выключение через 60 секунд", "60 سیکنڈ میں بند ہو رہا ہے"]),
    ("shutdown_body", ["{0} Run \"shutdown /a\" to cancel.", "{0} Zum Abbrechen „shutdown /a“ ausführen.", "{0} Ejecute «shutdown /a» para cancelar.", "{0} Exécutez « shutdown /a » pour annuler.", "{0} Execute \"shutdown /a\" para cancelar.", "{0} شغّل \"shutdown /a\" للإلغاء.", "{0} 运行“shutdown /a”可取消。", "{0} Выполните «shutdown /a» для отмены.", "{0} منسوخ کرنے کے لیے «shutdown /a» چلائیں۔"]),
    ("shutdown_comment", ["Velocity Download Manager: downloads finished. The computer shuts down in 60 seconds.", "Velocity Download Manager: Downloads abgeschlossen. Der Computer wird in 60 Sekunden heruntergefahren.", "Velocity Download Manager: descargas terminadas. El equipo se apagará en 60 segundos.", "Velocity Download Manager : téléchargements terminés. L'ordinateur s'éteindra dans 60 secondes.", "Velocity Download Manager: downloads concluídos. O computador será desligado em 60 segundos.", "Velocity Download Manager: انتهت التنزيلات. سيتم إيقاف تشغيل الكمبيوتر خلال 60 ثانية.", "Velocity Download Manager：下载已完成。计算机将在 60 秒后关机。", "Velocity Download Manager: загрузки завершены. Компьютер выключится через 60 секунд.", "Velocity Download Manager: ڈاؤن لوڈ مکمل۔ کمپیوٹر 60 سیکنڈ میں بند ہو جائے گا۔"]),
];

/// The Windows display language, mapped to a supported code.
fn windows_language() -> &'static str {
    // SAFETY: no arguments; returns a LANGID.
    let id = unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() };
    match id & 0x3ff {
        0x07 => "de",
        0x0a => "es",
        0x0c => "fr",
        0x16 => "pt-BR",
        0x01 => "ar",
        0x04 => "zh-Hans",
        0x20 => "ur",
        0x19 => "ru",
        _ => "en",
    }
}

/// Use this language from now on (the `language` setting; `VDM_LANGUAGE` wins, as in the UI).
pub fn set_language(setting: &str) {
    let env = std::env::var("VDM_LANGUAGE").unwrap_or_default();
    let code = if !env.is_empty() {
        env.as_str()
    } else {
        setting
    };
    let chosen = match code {
        "" => windows_language(),
        c => ORDER.iter().copied().find(|o| *o == c).unwrap_or("en"),
    };
    *CURRENT.write().unwrap_or_else(|p| p.into_inner()) = chosen;
}

fn column() -> usize {
    let cur = *CURRENT.read().unwrap_or_else(|p| p.into_inner());
    ORDER.iter().position(|o| *o == cur).unwrap_or(0)
}

/// The text for `key` in the current language (the key itself if unknown).
pub fn t(key: &'static str) -> &'static str {
    let col = column();
    TEXTS
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, v)| v[col])
        .unwrap_or(key)
}

/// `t(key)` with `{0}`, `{1}`… replaced by `args`.
pub fn f(key: &'static str, args: &[&str]) -> String {
    let mut s = t(key).to_owned();
    for (i, a) in args.iter().enumerate() {
        s = s.replace(&format!("{{{i}}}"), a);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_has_every_text_with_the_same_placeholders() {
        for (key, v) in TEXTS {
            let holes = |s: &str| (0..4).filter(|i| s.contains(&format!("{{{i}}}"))).count();
            for (lang, text) in ORDER.iter().zip(v.iter()) {
                assert!(!text.trim().is_empty(), "{key}/{lang}");
                assert_eq!(
                    holes(text),
                    holes(v[0]),
                    "{key}/{lang}: placeholders differ"
                );
            }
        }
        let mut keys: Vec<_> = TEXTS.iter().map(|(k, _)| *k).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), TEXTS.len(), "duplicate keys");
        for l in &LANGUAGES[1..] {
            assert!(ORDER.contains(l), "{l} has no column");
        }
    }

    #[test]
    fn language_codes() {
        for ok in ["", "de", "it", "sr-Latn", "zh-Hant-TW"] {
            assert!(valid_code(ok), "{ok}");
        }
        for bad in ["x", "..", "it/..", "a b", "1x", "it-", "\u{e9}n"] {
            assert!(!valid_code(bad), "{bad}");
        }
    }

    #[test]
    fn lookup_and_formatting() {
        set_language("de");
        assert_eq!(t("tray_exit"), "Beenden");
        assert_eq!(
            f("update_body", &["2.0.0"]),
            "Velocity 2.0.0 ist verfügbar. Öffnen Sie Optionen → Updates, um es zu installieren."
        );
        set_language("xx");
        assert_eq!(t("tray_exit"), "Exit", "unknown codes fall back to English");
        assert_eq!(t("no_such_key"), "no_such_key");
        set_language("en");
    }
}
