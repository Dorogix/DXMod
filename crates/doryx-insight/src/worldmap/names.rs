//! Russian names of what an edit changed («Что потеряно», §2.4): the subrecord types of the
//! compare, by record kind. Unknown types are shown as their four letters.

use super::walk::Kind;

/// The Russian name of subrecord `ty` of a record of `kind`.
pub fn subrecord_name(kind: Kind, ty: &[u8; 4]) -> String {
    let named = match (kind, ty) {
        (_, b"FLAG") => "отключение / флаги записи",
        (_, b"EDID") => "редакторский ID",
        (_, b"FULL") => "название",
        (_, b"VMAD") => "скрипты",
        // LAND
        (Kind::Land, b"VHGT") => "высоты",
        (Kind::Land, b"VTXT") => "раскраска текстур",
        (Kind::Land, b"ATXT") => "слои текстур",
        (Kind::Land, b"BTXT") => "основная текстура",
        (Kind::Land, b"VCLR") => "цвета вершин",
        (Kind::Land, b"VNML") => "нормали",
        (Kind::Land, b"DATA") => "флаги ландшафта",
        // NAVM
        (Kind::Navm, b"NVGE") => "форма навмеша",
        (Kind::Navm, b"NVNM") => "связи навмеша (двери, укрытия)",
        (Kind::Navm, b"ONAM" | b"PNAM" | b"NNAM") => "данные навмеша",
        // CELL
        (Kind::Cell, b"DATA") => "флаги ячейки",
        (Kind::Cell, b"XCLC") => "скрытые четверти ландшафта",
        (Kind::Cell, b"XCLW") => "высота воды",
        (Kind::Cell, b"XCWT") => "тип воды",
        (Kind::Cell, b"XLCN") => "локация",
        (Kind::Cell, b"XCLR") => "регионы",
        (Kind::Cell, b"XCIM") => "пространство изображения",
        (Kind::Cell, b"XCAS") => "акустика",
        (Kind::Cell, b"XCMO") => "музыка",
        (Kind::Cell, b"LTMP") => "шаблон освещения",
        (Kind::Cell, b"XCLL") => "освещение",
        (Kind::Cell, b"XCCM") => "климат",
        (Kind::Cell, b"XEZN") => "зона встреч",
        (Kind::Cell, b"XOWN") => "владелец",
        (Kind::Cell, b"XRNK") => "ранг владельца",
        (Kind::Cell, b"XWEM") => "карта окружения воды",
        (Kind::Cell, b"XNAM") => "шум воды",
        (Kind::Cell, b"XILL") => "освещение (шаблон)",
        (Kind::Cell, b"XWCN" | b"XWCU" | b"XWCS") => "течение воды",
        (Kind::Cell, b"TVDT" | b"MHDT") => "данные LOD (окклюзия, высоты)",
        // References
        (Kind::PersistentRef | Kind::TemporaryRef, b"DATA") => "позиция",
        (Kind::PersistentRef | Kind::TemporaryRef, b"NAME") => "другой объект",
        (Kind::PersistentRef | Kind::TemporaryRef, b"XESP") => "включение от родителя",
        (Kind::PersistentRef | Kind::TemporaryRef, b"XSCL") => "масштаб",
        (Kind::PersistentRef | Kind::TemporaryRef, b"XLRL") => "тип ссылки локации",
        (Kind::PersistentRef | Kind::TemporaryRef, b"XLRT") => "тип ссылки",
        (Kind::PersistentRef | Kind::TemporaryRef, b"XLKR") => "связанные ссылки",
        (Kind::PersistentRef | Kind::TemporaryRef, b"XTEL") => "телепорт двери",
        (Kind::PersistentRef | Kind::TemporaryRef, b"XNDP") => "дверь навмеша",
        (Kind::PersistentRef | Kind::TemporaryRef, b"XLOC") => "замок",
        (Kind::PersistentRef | Kind::TemporaryRef, b"XOWN") => "владелец",
        (Kind::PersistentRef | Kind::TemporaryRef, b"XRNK") => "ранг владельца",
        (Kind::PersistentRef | Kind::TemporaryRef, b"XEZN") => "зона встреч",
        (Kind::PersistentRef | Kind::TemporaryRef, b"XPRM") => "примитив",
        (Kind::PersistentRef | Kind::TemporaryRef, b"XLIG") => "свет",
        (Kind::PersistentRef | Kind::TemporaryRef, b"XRDS") => "радиус света",
        (Kind::PersistentRef | Kind::TemporaryRef, b"XEMI") => "излучение",
        (Kind::PersistentRef | Kind::TemporaryRef, b"XAPR" | b"XAPD") => "активирующие ссылки",
        (Kind::PersistentRef | Kind::TemporaryRef, b"XACT") => "действие",
        (Kind::PersistentRef | Kind::TemporaryRef, b"XLIB") => "левелед-список",
        (Kind::PersistentRef | Kind::TemporaryRef, b"XLCM") => "уровень",
        (Kind::PersistentRef | Kind::TemporaryRef, b"XLCN") => "локация (постоянная)",
        (Kind::PersistentRef | Kind::TemporaryRef, b"XCNT") => "количество",
        (Kind::PersistentRef | Kind::TemporaryRef, b"XTRI") => "слой столкновений",
        (Kind::PersistentRef | Kind::TemporaryRef, b"XMRK" | b"FNAM" | b"TNAM") => "маркер карты",
        (
            Kind::PersistentRef | Kind::TemporaryRef,
            b"XPOD" | b"XPTL" | b"XRMR" | b"LNAM" | b"INAM" | b"XLRM",
        ) => "комнаты и порталы",
        (Kind::PersistentRef | Kind::TemporaryRef, b"XHTW" | b"XWCN" | b"XWCU") => "вода",
        (Kind::PersistentRef | Kind::TemporaryRef, b"XATR") => "прикрепление",
        (Kind::PersistentRef | Kind::TemporaryRef, b"XHOR") => "лошадь",
        (Kind::PersistentRef | Kind::TemporaryRef, b"XLTW") => "свет-вода",
        (Kind::PersistentRef | Kind::TemporaryRef, b"XRGD" | b"XRGB") => "поза (рэгдолл)",
        (Kind::PersistentRef | Kind::TemporaryRef, b"XMBO" | b"XMBR") => "границы",
        (Kind::PersistentRef | Kind::TemporaryRef, b"XSPC") => "спавн-контейнер",
        (Kind::PersistentRef | Kind::TemporaryRef, b"XIS2") => "без позы бездействия",
        _ => "",
    };
    if named.is_empty() {
        String::from_utf8_lossy(ty).into_owned()
    } else {
        named.to_owned()
    }
}

/// Russian names of a list of subrecord types, in order and without repeats.
pub fn subrecord_names(kind: Kind, types: &[[u8; 4]]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for t in types {
        let n = subrecord_name(kind, t);
        if !out.contains(&n) {
            out.push(n);
        }
    }
    out
}
