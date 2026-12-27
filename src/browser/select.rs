//! 要素選択と「汎用操作で押させない」判定の純粋関数。
//!
//! 選択: testid・役割・名前で候補を絞り、ちょうど 1 つでなければ止める（0 件と複数件は別のエラー）。
//! 中心点が他の要素に覆われていたら押さない（`Candidate::hit`）。
//! 禁止判定（設計 §4）: AI の汎用操作（S9）が使う。固定手順（投稿など）は使わない。

use super::script::{Candidate, Point};
use crate::error::AppError;
use crate::x::urls::is_allowed_destination;
// 禁止パス表の正本は x::urls。従来の呼び名を保つために再公開する。
pub use crate::x::urls::is_forbidden_path;

/// 名前の照合（大文字小文字・空白の違いは無視する）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NameMatch {
    Exact(String),
    Contains(String),
}

/// 候補の絞り込み条件（指定した項目だけを見る）
#[derive(Debug, Clone, Default)]
pub struct Query {
    pub testid: Option<String>,
    pub role: Option<String>,
    pub name: Option<NameMatch>,
    pub in_article: Option<bool>,
    pub in_dialog: Option<bool>,
}

impl Query {
    pub fn new() -> Query {
        Query::default()
    }

    pub fn testid(mut self, testid: &str) -> Query {
        self.testid = Some(testid.to_string());
        self
    }

    pub fn role(mut self, role: &str) -> Query {
        self.role = Some(role.to_string());
        self
    }

    pub fn name_exact(mut self, name: &str) -> Query {
        self.name = Some(NameMatch::Exact(name.to_string()));
        self
    }

    pub fn name_contains(mut self, name: &str) -> Query {
        self.name = Some(NameMatch::Contains(name.to_string()));
        self
    }

    pub fn in_article(mut self, value: bool) -> Query {
        self.in_article = Some(value);
        self
    }

    pub fn in_dialog(mut self, value: bool) -> Query {
        self.in_dialog = Some(value);
        self
    }
}

/// 選択の失敗
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelectError {
    /// 一致する候補が無い
    NotFound,
    /// 複数一致した（件数つき）
    Ambiguous { count: usize },
    /// 一致したが透明（描画されていない）
    NotVisible,
    /// 一致したが無効（disabled）
    Disabled,
    /// 中心点が別の要素に覆われている
    Covered { by: String },
}

impl std::fmt::Display for SelectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SelectError::NotFound => f.write_str("no element matched"),
            SelectError::Ambiguous { count } => write!(f, "{count} elements matched"),
            SelectError::NotVisible => f.write_str("the element is not visible"),
            SelectError::Disabled => f.write_str("the element is disabled"),
            SelectError::Covered { .. } => f.write_str("the element is covered by another element"),
        }
    }
}

impl std::error::Error for SelectError {}

impl From<SelectError> for AppError {
    fn from(e: SelectError) -> Self {
        AppError::new(
            "BROWSER_UNEXPECTED_SCREEN",
            format!("The expected element could not be used: {e}."),
        )
    }
}

/// 空白をまとめ、小文字にし、引用符の `’` を `'` にそろえる
fn normalize(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
        .replace('\u{2019}', "'")
}

fn name_matches(name: &str, wanted: &NameMatch) -> bool {
    let name = normalize(name);
    match wanted {
        NameMatch::Exact(w) => name == normalize(w),
        NameMatch::Contains(w) => name.contains(&normalize(w)),
    }
}

fn matches(c: &Candidate, q: &Query) -> bool {
    q.testid.as_deref().is_none_or(|t| c.testid == t)
        && q.role.as_deref().is_none_or(|r| c.role == r)
        && q.name.as_ref().is_none_or(|n| name_matches(&c.name, n))
        && q.in_article.is_none_or(|v| c.in_article == v)
        && q.in_dialog.is_none_or(|v| c.in_dialog == v)
}

/// 条件に一致する候補（順序は元のまま）
pub fn find<'a>(candidates: &'a [Candidate], q: &Query) -> Vec<&'a Candidate> {
    candidates.iter().filter(|c| matches(c, q)).collect()
}

/// ちょうど 1 つに絞る。0 件は `NotFound`、複数は `Ambiguous`
pub fn select_one<'a>(
    candidates: &'a [Candidate],
    q: &Query,
) -> Result<&'a Candidate, SelectError> {
    let mut found = find(candidates, q);
    match found.len() {
        0 => Err(SelectError::NotFound),
        1 => Ok(found.remove(0)),
        count => Err(SelectError::Ambiguous { count }),
    }
}

/// 押せる状態か確かめ、クリックする点を返す（描画されている・有効・覆われていない）
pub fn clickable_point(c: &Candidate) -> Result<Point, SelectError> {
    if !c.visible {
        return Err(SelectError::NotVisible);
    }
    if c.disabled {
        return Err(SelectError::Disabled);
    }
    if !c.hit {
        let by = c
            .covered_by
            .as_ref()
            .map(|b| {
                if b.testid.is_empty() {
                    b.tag.clone()
                } else {
                    b.testid.clone()
                }
            })
            .unwrap_or_default();
        return Err(SelectError::Covered { by });
    }
    Ok(c.center)
}

// ---- 汎用操作で押させない判定（設計 §4）----

/// 汎用操作を拒否する理由
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Forbidden {
    /// 押させない testid
    Testid,
    /// 投稿（article）の中のボタン
    ArticleButton,
    /// 投稿欄の中のボタン（入力欄は可）
    ComposerButton,
    /// 許可外の移動先（外部ホスト・禁止パス）
    Destination,
    /// 投稿そのもの・投稿を含む要素
    Article,
    /// ダイアログ・シートの中の、閉じる系でないボタン
    DialogButton,
    /// リンクでも閉じる系でもない、メニューの項目
    MenuItem,
    /// 押す点で実際に当たる要素が読めない・候補と別の要素
    HitTarget,
    /// 許可外のキー
    Key,
    /// 入力できない欄・長すぎる文字列・欄に当たっていない
    TextInput,
    /// 操作できない場所（別ホスト・禁止パス）
    Location,
}

impl Forbidden {
    /// 固定の短い説明（AI へ返してよい）
    pub fn message(&self) -> &'static str {
        match self {
            Forbidden::Testid => "This control is not allowed for generic actions.",
            Forbidden::ArticleButton => {
                "Buttons inside a post are not allowed for generic actions."
            }
            Forbidden::ComposerButton => {
                "Buttons inside the post composer are not allowed for generic actions."
            }
            Forbidden::Article => "Posts cannot be clicked by generic actions.",
            Forbidden::DialogButton => {
                "Inside a dialog, generic actions may only press close, cancel or back controls."
            }
            Forbidden::MenuItem => {
                "Menu items that are not links are not allowed for generic actions."
            }
            Forbidden::HitTarget => {
                "The point to click does not clearly reach the selected control, so nothing was clicked."
            }
            Forbidden::Destination => {
                "This link leads to a page that generic actions may not open."
            }
            Forbidden::Key => "This key is not allowed for generic actions.",
            Forbidden::TextInput => {
                "Text can only be typed into a visible text field, up to 512 characters."
            }
            Forbidden::Location => "Generic actions are not allowed on this page.",
        }
    }
}

impl std::fmt::Display for Forbidden {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for Forbidden {}

impl From<Forbidden> for AppError {
    fn from(e: Forbidden) -> Self {
        let code = if e == Forbidden::Location {
            "BROWSER_OFFSITE"
        } else {
            "BROWSER_ACTION_FORBIDDEN"
        };
        AppError::new(code, e.message())
    }
}

/// 汎用操作で入力できる最大文字数
pub const MAX_TYPED_CHARS: usize = 512;

/// 押させない testid（完全一致）
const FORBIDDEN_TESTIDS: &[&str] = &[
    "tweetButton",
    "tweetButtonInline",
    "reply",
    "retweet",
    "unretweet",
    "like",
    "unlike",
    "bookmark",
    "removeBookmark",
    "confirmationSheetConfirm",
    "userActions",
    "caret",
    "retweetConfirm",
    "unretweetConfirm",
    // アカウントの切り替え・追加・ログアウトの入口（別のアカウントへ移らせない。`accountswitcher` を含む testid も不可）
    "SideNav_AccountSwitcher_Button",
    "AccountSwitcher_Logout_Button",
    "AccountSwitcher_AddAccount_Button",
];

/// 名前に含まれていたら、アカウントの切り替え・追加・ログアウトの操作とみなす語（正規化した部分一致。9 言語）
const FORBIDDEN_ACCOUNT_FRAGMENTS: &[&str] = &[
    // en
    "account menu",
    "switch account",
    "add an existing account",
    "add existing account",
    "log out",
    "sign out",
    // ja
    "アカウントメニュー",
    "アカウントを切り替え",
    "アカウントの切り替え",
    "既存のアカウントを追加",
    "ログアウト",
    // de
    "kontomenü",
    "konto wechseln",
    "bestehendes konto hinzufügen",
    "abmelden",
    // es
    "menú de cuenta",
    "cambiar de cuenta",
    "añadir una cuenta existente",
    "agregar una cuenta existente",
    "cerrar sesión",
    // fr
    "menu du compte",
    "changer de compte",
    "ajouter un compte existant",
    "se déconnecter",
    // ko
    "계정 메뉴",
    "계정 전환",
    "기존 계정 추가",
    "로그아웃",
    // pt-BR
    "menu da conta",
    "trocar de conta",
    "alternar conta",
    "adicionar uma conta existente",
    // zh-CN
    "账号菜单",
    "切换账号",
    "添加现有账号",
    "退出登录",
    "注销",
    // zh-TW
    "帳號選單",
    "切換帳號",
    "新增現有帳號",
    "登出",
];

/// ボタンの名前が、外へ影響する操作そのもの（testid が変わっても押させない。正規化した完全一致）。
/// 製品の 9 言語（en・ja・de・es・fr・ko・pt-BR・zh-CN・zh-TW）の表示語を並べる
const FORBIDDEN_BUTTON_NAMES: &[&str] = &[
    // en
    "post",
    "post all",
    "tweet",
    "reply",
    "repost",
    "undo repost",
    "retweet",
    "quote",
    "like",
    "unlike",
    "bookmark",
    "delete",
    "delete post",
    "follow",
    "unfollow",
    "following",
    "block",
    "unblock",
    "mute",
    "unmute",
    "send",
    "subscribe",
    "liked",
    "reposted",
    "retweeted",
    "bookmarked",
    // ja
    "ポスト",
    "ポストする",
    "すべてポスト",
    "返信",
    "返信する",
    "リポスト",
    "リポストを取り消す",
    "引用",
    "引用する",
    "いいね",
    "いいねを取り消す",
    "いいねする",
    "いいねしました",
    "いいね済み",
    "リポストしました",
    "リポスト済み",
    "ブックマークする",
    "ブックマーク済み",
    "ブックマーク",
    "削除",
    "ポストを削除",
    "フォロー",
    "フォローする",
    "フォロー解除",
    "フォロー中",
    "ブロック",
    "ブロック解除",
    "ミュート",
    "ミュート解除",
    "送信",
    "登録",
    "購読",
    "購読する",
    // de
    "posten",
    "antworten",
    "reposten",
    "repost rückgängig machen",
    "zitieren",
    "gefällt mir",
    "gefällt mir nicht mehr",
    "lesezeichen",
    "löschen",
    "folgen",
    "entfolgen",
    "nicht mehr folgen",
    "folge ich",
    "blockieren",
    "blockierung aufheben",
    "stummschalten",
    "stummschaltung aufheben",
    "senden",
    "abonnieren",
    "gefällt",
    "repostet",
    "gespeichert",
    // es
    "postear",
    "publicar",
    "responder",
    "repostear",
    "deshacer repost",
    "citar",
    "me gusta",
    "ya no me gusta",
    "guardar",
    "eliminar",
    "seguir",
    "dejar de seguir",
    "siguiendo",
    "bloquear",
    "desbloquear",
    "silenciar",
    "dejar de silenciar",
    "enviar",
    "suscribirse",
    "te gusta",
    "reposteado",
    "guardado",
    // fr
    "poster",
    "répondre",
    "reposter",
    "annuler le repost",
    "citer",
    "j'aime",
    "je n'aime plus",
    "supprimer",
    "suivre",
    "ne plus suivre",
    "abonné",
    "abonné(e)",
    "bloquer",
    "débloquer",
    "masquer",
    "mettre en sourdine",
    "réactiver le son",
    "envoyer",
    "s'abonner",
    "aimé",
    "reposté",
    "enregistré",
    "ajouté aux signets",
    // ko
    "게시하기",
    "게시",
    "답글",
    "답글 달기",
    "리포스트",
    "리포스트 취소",
    "인용",
    "마음에 들어요",
    "마음에 들어요 취소",
    "삭제",
    "팔로우",
    "팔로잉",
    "언팔로우",
    "차단",
    "차단 해제",
    "뮤트",
    "뮤트 해제",
    "보내기",
    "구독",
    "구독하기",
    "마음에 듦",
    "마음에 들어 함",
    "리포스트함",
    "리포스트됨",
    "북마크됨",
    // pt-BR
    "postar",
    "repostar",
    "desfazer repost",
    "curtir",
    "descurtir",
    "excluir",
    "seguindo",
    "deixar de seguir",
    "reativar",
    "reativar som",
    "inscrever-se",
    "curtido",
    "repostado",
    "salvo",
    "sair",
    // zh-CN
    "发帖",
    "发布",
    "回复",
    "转帖",
    "撤销转帖",
    "引用",
    "喜欢",
    "取消喜欢",
    "删除",
    "关注",
    "正在关注",
    "取消关注",
    "屏蔽",
    "取消屏蔽",
    "隐藏",
    "静音",
    "取消静音",
    "发送",
    "订阅",
    "已喜欢",
    "已转帖",
    "已添加书签",
    "已加入书签",
    "退出",
    // zh-TW
    "發佈",
    "發文",
    "回覆",
    "轉發",
    "取消轉發",
    "喜歡",
    "收回喜歡",
    "刪除",
    "跟隨",
    "跟隨中",
    "取消跟隨",
    "追蹤",
    "封鎖",
    "解除封鎖",
    "靜音",
    "解除靜音",
    "傳送",
    "發送",
    "訂閱",
    "已喜歡",
    "已轉發",
    "已加入書籤",
];

/// `@` の無い名前でも相手への操作とみなす、フォロー・ブロック・ミュート・購読・参加と脱退の動詞。
/// ラテン文字の言語は単語単位で照合する（`followers` には当てない）
const FORBIDDEN_VERB_WORDS: &[&str] = &[
    // en
    "follow",
    "unfollow",
    "block",
    "unblock",
    "mute",
    "unmute",
    "subscribe",
    "unsubscribe",
    "join",
    "leave",
    // de
    "folgen",
    "entfolgen",
    "blockieren",
    "stummschalten",
    "abonnieren",
    "beitreten",
    "verlassen",
    // es
    "seguir",
    "bloquear",
    "desbloquear",
    "silenciar",
    "suscribirse",
    "suscribirme",
    "suscríbete",
    "unirse",
    "unirme",
    "únete",
    "abandonar",
    "salir",
    // fr
    "suivre",
    "bloquer",
    "débloquer",
    "sourdine",
    "abonner",
    "désabonner",
    "rejoindre",
    "quitter",
    // pt-BR（単独の "sair" はログアウトなので、完全一致の表だけに置く）
    "inscrever",
    "assinar",
    "participar",
    "sair da comunidade",
];

/// [`FORBIDDEN_VERB_WORDS`] の日本語・韓国語・中国語（部分一致）
const FORBIDDEN_VERB_FRAGMENTS: &[&str] = &[
    // ja
    "フォロー",
    "ブロック",
    "ミュート",
    "購読",
    "サブスク",
    "登録する",
    "参加",
    "退出する",
    "脱退",
    // ko
    "팔로우",
    "차단",
    "뮤트",
    "구독",
    "가입",
    "탈퇴",
    // zh-CN
    "关注",
    "屏蔽",
    "静音",
    "订阅",
    "加入",
    "退出社群",
    "退出社区",
    "离开社群",
    // zh-TW
    "跟隨",
    "追蹤",
    "封鎖",
    "靜音",
    "訂閱",
    "退出社團",
    "離開社群",
];

/// 動詞を含むが一覧や人を指す語（部分一致の前に除く。それ自体が操作の名前は完全一致の表が止める）
const LIST_NAMES: &[&str] = &[
    "フォロー中",
    "参加者",
    "正在关注",
    "关注者",
    "跟隨中",
    "跟隨者",
    "追蹤中",
    "追蹤者",
];

/// 名前の前に付く動詞（`Follow @name` など。正規化した前方一致）
const FORBIDDEN_NAME_PREFIXES: &[&str] = &[
    "follow ",
    "unfollow ",
    "following ",
    "block ",
    "unblock ",
    "mute ",
    "unmute ",
    "seguir ",
    "dejar de seguir ",
    "folgen ",
    "suivre ",
    "bloquear ",
    "bloquer ",
    "关注 ",
    "跟隨 ",
    "追蹤 ",
];

/// 名前に `@` を含むとき、この語があれば相手を対象にした操作とみなす（`@name をフォロー`・`@name님 팔로우` など。部分一致）
const FORBIDDEN_HANDLE_VERBS: &[&str] = &[
    "follow",
    "block",
    "mute",
    "seguir",
    "folgen",
    "suivre",
    "bloque",
    "silenci",
    "フォロー",
    "ブロック",
    "ミュート",
    "팔로우",
    "차단",
    "뮤트",
    "关注",
    "屏蔽",
    "静音",
    "跟隨",
    "追蹤",
    "封鎖",
    "靜音",
    // 購読・購読の解除（`Subscribe to @name` など）
    "subscribe",
    "サブスク",
    "登録",
    "購読",
    "abonn",
    "suscri",
    "구독",
    "assin",
    "inscrev",
    "inscri",
    "订阅",
    "訂閱",
    // アカウントの切り替え・ログアウト（`Switch to @name`・`Log out @name` など）
    "switch",
    "cambiar",
    "wechseln",
    "changer",
    "切り替え",
    "切替",
    "전환",
    "trocar",
    "alternar",
    "切换",
    "切換",
    "log out",
    "logout",
    "sign out",
    "cerrar sesión",
    "abmelden",
    "déconnect",
    "ログアウト",
    "로그아웃",
    "sair",
    "登出",
    "退出",
    "注销",
];

/// ボタン・メニューの項目の名前に含まれていたら、通知の設定を変える操作とみなす語（正規化した部分一致。9 言語）。
/// 通知のページへ移るだけのリンクには掛けない
const FORBIDDEN_NOTIFICATION_FRAGMENTS: &[&str] =
    &["notif", "benachrichtig", "mitteilung", "通知", "알림"];

fn is_notification_setting(name: &str) -> bool {
    let name = normalize(name);
    FORBIDDEN_NOTIFICATION_FRAGMENTS
        .iter()
        .any(|f| name.contains(f))
}

/// 件数（`12`・`1.2k`・`1.2万` など）だけの語か
fn is_count(word: &str) -> bool {
    word.starts_with(|c: char| c.is_ascii_digit())
        && word
            .chars()
            .all(|c| c.is_ascii_digit() || ".,+kmb件万億亿萬천만억".contains(c))
}

/// 区分の前後の件数を除いた名前
fn without_counts(segment: &str) -> String {
    let words: Vec<&str> = segment.trim_end_matches('.').split_whitespace().collect();
    let start = words
        .iter()
        .position(|w| !is_count(w))
        .unwrap_or(words.len());
    let end = words
        .iter()
        .rposition(|w| !is_count(w))
        .map_or(start, |i| i + 1);
    words[start..end].join(" ")
}

/// 名前そのもの、または件数つきの名前（`12 Likes. Like`）の区分が、操作の名前の表にあるか
fn has_forbidden_segment(name: &str) -> bool {
    name.split(". ")
        .flat_map(|part| part.split(['。', '、', '，']))
        .any(|segment| FORBIDDEN_BUTTON_NAMES.contains(&without_counts(segment).as_str()))
}

/// 相手を指す `@` が無くても、相手への操作の動詞を含むか
fn has_forbidden_verb(name: &str) -> bool {
    let words: Vec<&str> = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let words = format!(" {} ", words.join(" "));
    let rest = LIST_NAMES
        .iter()
        .fold(name.to_string(), |rest, list| rest.replace(list, " "));
    FORBIDDEN_VERB_WORDS
        .iter()
        .any(|v| words.contains(&format!(" {v} ")))
        || FORBIDDEN_VERB_FRAGMENTS.iter().any(|v| rest.contains(v))
}

fn is_forbidden_button_name(name: &str) -> bool {
    let name = normalize(name);
    FORBIDDEN_ACCOUNT_FRAGMENTS.iter().any(|f| name.contains(f))
        || has_forbidden_segment(&name)
        || has_forbidden_verb(&name)
        || FORBIDDEN_NAME_PREFIXES
            .iter()
            .any(|prefix| name.starts_with(prefix))
        || ((name.contains('@') || name.contains('＠'))
            && FORBIDDEN_HANDLE_VERBS.iter().any(|v| name.contains(v)))
}

/// ダイアログ・シートの中で押してよいボタンの名前（閉じる・やめる・戻る系。正規化した完全一致。9 言語）
const CLOSE_BUTTON_NAMES: &[&str] = &[
    // en
    "close",
    "not now",
    "cancel",
    "dismiss",
    "back",
    "skip",
    "skip for now",
    "maybe later",
    // ja
    "閉じる",
    "今はしない",
    "後で",
    "キャンセル",
    "戻る",
    "スキップ",
    // de
    "schließen",
    "jetzt nicht",
    "abbrechen",
    "zurück",
    "überspringen",
    // es
    "cerrar",
    "ahora no",
    "cancelar",
    "atrás",
    "volver",
    "omitir",
    // fr
    "fermer",
    "pas maintenant",
    "annuler",
    "retour",
    "passer",
    "ignorer",
    // ko
    "닫기",
    "나중에",
    "지금은 안 함",
    "취소",
    "뒤로",
    "건너뛰기",
    // pt-BR
    "fechar",
    "agora não",
    "voltar",
    "pular",
    // zh-CN
    "关闭",
    "以后再说",
    "暂时不要",
    "取消",
    "返回",
    "跳过",
    // zh-TW
    "關閉",
    "稍後再說",
    "暫時不要",
    "返回",
    "略過",
];

/// 閉じる系の testid（小文字にして比べる）
fn is_close_testid(testid: &str) -> bool {
    let lower = testid.to_lowercase();
    lower == "close"
        || lower == "confirmationsheetcancel"
        || lower.ends_with("-close")
        || lower.ends_with("-back")
        || lower.ends_with("dismiss")
}

/// ダイアログ・シートの中のボタンのうち、閉じる系だけが許される
fn is_close_control(c: &Candidate) -> bool {
    is_close_testid(&c.testid) || CLOSE_BUTTON_NAMES.contains(&normalize(&c.name).as_str())
}

/// 押させない testid の接尾辞（小文字）
const FORBIDDEN_TESTID_SUFFIXES: &[&str] = &[
    "-unblock",
    "-block",
    "-mute",
    "-unmute",
    "-cancel",
    "-subscribe",
    "-unsubscribe",
];

/// 押させない testid か（`*-follow`・`*-unfollow`・DM 関係を含む。大文字小文字は区別しない）
pub fn is_forbidden_testid(testid: &str) -> bool {
    if testid.is_empty() {
        return false;
    }
    let lower = testid.to_lowercase();
    FORBIDDEN_TESTIDS
        .iter()
        .any(|t| t.eq_ignore_ascii_case(testid))
        || lower.contains("accountswitcher")
        || lower.ends_with("-follow")
        || lower.ends_with("-unfollow")
        || FORBIDDEN_TESTID_SUFFIXES.iter().any(|s| lower.ends_with(s))
        || lower.starts_with("dm")
        || lower.contains("senddm")
        || lower.contains("-dm")
        || lower.contains("dm_")
        || lower.contains("directmessage")
}

fn is_button_like(c: &Candidate) -> bool {
    matches!(
        c.role.as_str(),
        "button" | "menuitem" | "switch" | "checkbox" | "radio" | "tab" | "option"
    ) || c.tag == "button"
}

fn is_menu_item(c: &Candidate) -> bool {
    matches!(
        c.role.as_str(),
        "menuitem" | "menuitemradio" | "menuitemcheckbox"
    )
}

fn is_text_field(c: &Candidate) -> bool {
    matches!(c.role.as_str(), "textbox" | "searchbox")
}

/// 汎用の click を許してよい要素か。許さない理由があれば返す。
/// 候補そのものと、中心点で実際に当たる要素（`hit_target`）の両方に同じ判定を掛ける。
/// 当たり判定が読めない（iframe・shadow root 越しなど）・別の要素に当たる場合は押させない
pub fn check_click(c: &Candidate) -> Result<(), Forbidden> {
    if c.role == "article" || c.tag == "article" || c.contains_article {
        return Err(Forbidden::Article);
    }
    check_element(c)?;
    let hit = check_hit_target(c)?;
    check_element(&hit.as_candidate(c))
}

/// 中心点で実際に当たる要素が、読めて（iframe・opaque でなく）、記事でなく、候補自身であること
pub fn check_hit_target(c: &Candidate) -> Result<&crate::browser::script::HitTarget, Forbidden> {
    let hit = c.hit_target.as_ref().ok_or(Forbidden::HitTarget)?;
    if hit.opaque || matches!(hit.tag.as_str(), "iframe" | "frame" | "object" | "embed") {
        return Err(Forbidden::HitTarget);
    }
    if hit.tag == "article" || hit.role == "article" {
        return Err(Forbidden::Article);
    }
    if !hit.is_same_element(c) {
        return Err(Forbidden::HitTarget);
    }
    Ok(hit)
}

/// 押す直前に取り直した当たり判定が、集めたときの当たり判定と同じ要素か
pub fn check_same_hit(
    collected: &Candidate,
    now: Option<&crate::browser::script::HitTarget>,
) -> Result<(), Forbidden> {
    match (collected.hit_target.as_ref(), now) {
        (Some(before), Some(after)) if !after.opaque && before == after => Ok(()),
        _ => Err(Forbidden::HitTarget),
    }
}

/// アカウントの切り替え先・追加・ログアウトの項目か、相手を対象にした操作か。
/// 名前に `@` を含むボタン・メニューの項目・選択肢はどこにあっても、ダイアログ・シートの中ではリンクも、該当とみなす。
/// 名前が切り替え・ログアウトの語を含むリンクも同じ（ボタンは `is_forbidden_button_name` が見る）
fn is_account_item(c: &Candidate) -> bool {
    let name = normalize(&c.name);
    let has_handle = name.contains('@') || name.contains('＠');
    let in_cover = c.in_dialog || c.in_sheet;
    let linkish = matches!(c.role.as_str(), "link" | "menuitem" | "menuitemradio");
    let pressable = matches!(
        c.role.as_str(),
        "button" | "menuitem" | "menuitemradio" | "menuitemcheckbox" | "option"
    ) || c.tag == "button";
    (has_handle && (pressable || (in_cover && c.role == "link")))
        || (linkish && FORBIDDEN_ACCOUNT_FRAGMENTS.iter().any(|f| name.contains(f)))
        || (linkish && has_handle && FORBIDDEN_HANDLE_VERBS.iter().any(|v| name.contains(v)))
}

/// 1 つの要素についての click の判定
fn check_element(c: &Candidate) -> Result<(), Forbidden> {
    // 一覧の切り替えのタブ（「いいね」など）は、名前が操作と同じでも押せる
    let pressable = c.role != "tab" && (c.tag == "button" || is_button_like(c) || is_menu_item(c));
    if is_forbidden_testid(&c.testid) || (pressable && is_forbidden_button_name(&c.name)) {
        return Err(Forbidden::Testid);
    }
    if is_account_item(c) {
        return Err(Forbidden::Testid);
    }
    if c.in_article && is_button_like(c) {
        return Err(Forbidden::ArticleButton);
    }
    if c.in_composer && !is_text_field(c) {
        return Err(Forbidden::ComposerButton);
    }
    if (c.in_dialog || c.in_sheet) && is_button_like(c) && !is_close_control(c) {
        return Err(Forbidden::DialogButton);
    }
    if pressable && is_notification_setting(&c.name) {
        return Err(Forbidden::Testid);
    }
    // メニューの項目の多くは設定や相手への操作（リポストの非表示・報告・リストへの追加など）で、名前は表で網羅できない
    if is_menu_item(c) && c.href_path.is_none() && c.href_host.is_none() && !is_close_control(c) {
        return Err(Forbidden::MenuItem);
    }
    if c.href_host.is_some() || c.href_path.as_deref().is_some_and(is_forbidden_path) {
        return Err(Forbidden::Destination);
    }
    Ok(())
}

/// 汎用の入力を許してよい要素・文字列か（欄に当たっていて、password でなく、512 文字まで）
pub fn check_type(c: &Candidate, text: &str) -> Result<(), Forbidden> {
    let allowed = is_text_field(c)
        && c.input_type != "password"
        && c.visible
        && !c.disabled
        && c.hit
        && !c.in_article
        && text.chars().count() <= MAX_TYPED_CHARS;
    if allowed {
        Ok(())
    } else {
        Err(Forbidden::TextInput)
    }
}

/// 汎用の key を許すか（Escape・Tab・Shift+Tab・矢印・PageUp/Down・Home/End だけ。Enter・修飾キーは不可）
pub fn check_key(key: &str) -> Result<(), Forbidden> {
    const ALLOWED: &[&str] = &[
        "Escape",
        "Tab",
        "Shift+Tab",
        "ArrowUp",
        "ArrowDown",
        "ArrowLeft",
        "ArrowRight",
        "PageUp",
        "PageDown",
        "Home",
        "End",
    ];
    if ALLOWED.contains(&key) {
        Ok(())
    } else {
        Err(Forbidden::Key)
    }
}

/// 汎用操作をしてよいページか（最上位が `x.com`、禁止パスでない）
pub fn check_location(host: &str, path: &str) -> Result<(), Forbidden> {
    if is_allowed_destination(host, path) {
        Ok(())
    } else {
        Err(Forbidden::Location)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::script::{CoveredBy, HitTarget};

    /// 当たり判定が候補そのものである前提で `check_click` を呼ぶ（個別の判定を試すため）
    fn check_click(c: &Candidate) -> Result<(), Forbidden> {
        let mut c = c.clone();
        c.hit_target = Some(HitTarget::mirror(&c));
        super::check_click(&c)
    }

    fn cand(testid: &str, role: &str, name: &str) -> Candidate {
        Candidate {
            testid: testid.to_string(),
            role: role.to_string(),
            name: name.to_string(),
            visible: true,
            hit: true,
            center: Point { x: 10.0, y: 20.0 },
            ..Candidate::default()
        }
    }

    #[test]
    fn select_one_distinguishes_zero_and_many() {
        let list = vec![
            cand("a", "button", "Post"),
            cand("b", "button", "Post"),
            cand("c", "link", "Home"),
        ];
        let by_role = Query::new().role("button").name_exact("  post ");
        assert_eq!(
            select_one(&list, &by_role).unwrap_err(),
            SelectError::Ambiguous { count: 2 }
        );
        assert_eq!(
            select_one(&list, &Query::new().testid("zzz")).unwrap_err(),
            SelectError::NotFound
        );
        assert_eq!(
            select_one(&list, &Query::new().name_contains("HOM"))
                .unwrap()
                .testid,
            "c"
        );
    }

    #[test]
    fn region_filters_narrow_candidates() {
        let mut inside = cand("a", "button", "Close");
        inside.in_dialog = true;
        let outside = cand("b", "button", "Close");
        let list = vec![inside, outside];
        let q = Query::new().name_exact("Close").in_dialog(true);
        assert_eq!(select_one(&list, &q).unwrap().testid, "a");
    }

    #[test]
    fn clickable_point_rejects_covered_disabled_and_invisible() {
        let mut c = cand("a", "button", "Go");
        assert_eq!(clickable_point(&c).unwrap(), Point { x: 10.0, y: 20.0 });
        c.hit = false;
        c.covered_by = Some(CoveredBy {
            tag: "div".into(),
            testid: "sheetDialog".into(),
            role: String::new(),
        });
        assert_eq!(
            clickable_point(&c).unwrap_err(),
            SelectError::Covered {
                by: "sheetDialog".into()
            }
        );
        c.hit = true;
        c.disabled = true;
        assert_eq!(clickable_point(&c).unwrap_err(), SelectError::Disabled);
        c.disabled = false;
        c.visible = false;
        assert_eq!(clickable_point(&c).unwrap_err(), SelectError::NotVisible);
    }

    #[test]
    fn forbidden_testids_are_blocked() {
        for id in [
            "tweetButton",
            "tweetButtonInline",
            "reply",
            "retweet",
            "unretweet",
            "like",
            "unlike",
            "bookmark",
            "removeBookmark",
            "confirmationSheetConfirm",
            "userActions",
            "caret",
            "1234-follow",
            "1234-unfollow",
            "sendDMFromProfile",
            "DM_Button",
            "dmComposerSendButton",
        ] {
            assert!(is_forbidden_testid(id), "{id}");
            assert_eq!(
                check_click(&cand(id, "button", "x")),
                Err(Forbidden::Testid)
            );
        }
        for id in [
            "",
            "primaryColumn",
            "SearchBox_Search_Input",
            "app-bar-close",
        ] {
            assert!(!is_forbidden_testid(id), "{id}");
        }
    }

    #[test]
    fn buttons_named_like_outward_actions_are_blocked() {
        for name in [
            "Post",
            " post  ",
            "Reply",
            "Repost",
            "Delete",
            "Follow @bob",
            "Following",
        ] {
            assert_eq!(
                check_click(&cand("", "button", name)),
                Err(Forbidden::Testid),
                "{name}"
            );
        }
        // 名前が似ているだけのもの・ボタン型でない要素は止めない
        assert_eq!(check_click(&cand("", "button", "Posts")), Ok(()));
        assert_eq!(check_click(&cand("", "tab", "Following")), Ok(()));
        assert_eq!(check_click(&cand("", "link", "Post")), Ok(()));
        assert!(is_forbidden_testid("retweetConfirm") && is_forbidden_testid("unretweetConfirm"));
    }

    #[test]
    fn account_switching_controls_are_blocked() {
        for id in [
            "SideNav_AccountSwitcher_Button",
            "AccountSwitcher_Logout_Button",
            "sidenav_accountswitcher_button",
        ] {
            assert!(is_forbidden_testid(id), "{id}");
            assert_eq!(
                check_click(&cand(id, "button", "x")),
                Err(Forbidden::Testid)
            );
        }
        for name in [
            "Account menu",
            "Switch to @bob",
            "Add an existing account",
            "Log out @bob",
            "アカウントメニュー",
            "既存のアカウントを追加",
            "@bobからログアウト",
            "Kontomenü",
            "Cambiar de cuenta",
            "Menu du compte",
            "계정 메뉴",
            "Menu da conta",
            "切换账号",
            "帳號選單",
        ] {
            for role in ["button", "menuitem", "link"] {
                assert_eq!(
                    check_click(&cand("", role, name)),
                    Err(Forbidden::Testid),
                    "{role} {name}"
                );
            }
        }
        // メニューの中の @ユーザー名の項目（切り替え先）と、ダイアログの中のリンク
        assert_eq!(
            check_click(&cand("UserCell", "menuitem", "Bob @bob")),
            Err(Forbidden::Testid)
        );
        let mut in_dialog = cand("UserCell", "link", "Bob @bob");
        in_dialog.in_dialog = true;
        assert_eq!(check_click(&in_dialog), Err(Forbidden::Testid));
        // ふつうのリンク・@ の無い名前は止めない
        assert_eq!(check_click(&cand("", "link", "Bob @bob")), Ok(()));
        assert_eq!(check_click(&cand("", "link", "Accounts of note")), Ok(()));
    }

    #[test]
    fn pressables_naming_a_handle_and_subscriptions_are_blocked_anywhere() {
        for role in [
            "button",
            "menuitem",
            "menuitemradio",
            "menuitemcheckbox",
            "option",
        ] {
            assert_eq!(
                check_click(&cand("", role, "Bob @bob")),
                Err(Forbidden::Testid),
                "{role}"
            );
        }
        for name in [
            "Subscribe to @bob",
            "Unsubscribe to @bob",
            "@bobさんをサブスクする",
            "S’abonner à @bob",
            "Suscribirse a @bob",
            "@bob님 구독",
            "Assinar @bob",
            "订阅 @bob",
            "訂閱 @bob",
        ] {
            assert_eq!(
                check_click(&cand("", "link", name)),
                Err(Forbidden::Testid),
                "{name}"
            );
        }
        for testid in ["1234-subscribe", "1234-unsubscribe"] {
            assert_eq!(
                check_click(&cand(testid, "button", "x")),
                Err(Forbidden::Testid),
                "{testid}"
            );
        }
        assert_eq!(check_click(&cand("", "tab", "Following")), Ok(()));
        assert_eq!(check_click(&cand("", "button", "More")), Ok(()));
    }

    #[test]
    fn a_menu_item_is_blocked_unless_it_is_a_link_or_a_close_control() {
        for role in ["menuitem", "menuitemradio", "menuitemcheckbox"] {
            for name in ["Turn off reposts", "Report", "リポストを表示しない", ""] {
                assert_eq!(
                    check_click(&cand("", role, name)),
                    Err(Forbidden::MenuItem),
                    "{role} {name}"
                );
            }
            assert_eq!(check_click(&cand("", role, "Cancel")), Ok(()), "{role}");
        }
        let mut link = cand("", "menuitem", "Topics");
        link.href_path = Some("/alice/topics".into());
        assert_eq!(check_click(&link), Ok(()));
        link.href_path = Some("/settings/account".into());
        assert_eq!(check_click(&link), Err(Forbidden::Destination));
    }

    #[test]
    fn a_switch_with_a_forbidden_name_is_blocked_but_a_tab_is_not() {
        for role in ["switch", "checkbox", "radio", "option", "menuitemcheckbox"] {
            for name in ["Turn on notifications", "いいね"] {
                assert_eq!(
                    check_click(&cand("", role, name)),
                    Err(Forbidden::Testid),
                    "{role} {name}"
                );
            }
        }
        assert_eq!(check_click(&cand("", "tab", "いいね")), Ok(()));
    }

    #[test]
    fn a_button_that_changes_notifications_is_blocked_but_the_link_is_not() {
        for name in [
            "Turn on notifications",
            "Notify",
            "通知をオンにする",
            "Benachrichtigungen aktivieren",
            "Activar notificaciones",
            "알림 켜기",
            "开启通知",
        ] {
            assert_eq!(
                check_click(&cand("", "button", name)),
                Err(Forbidden::Testid),
                "{name}"
            );
        }
        let mut link = cand("AppTabBar_Notifications_Link", "link", "Notifications");
        link.href_path = Some("/notifications".into());
        assert_eq!(check_click(&link), Ok(()));
    }

    #[test]
    fn article_and_composer_buttons_are_blocked() {
        let mut in_post = cand("", "button", "Share post");
        in_post.in_article = true;
        assert_eq!(check_click(&in_post), Err(Forbidden::ArticleButton));
        // article 内でも、押せるボタン型でない要素（テキスト）はここでは止めない
        let mut text = cand("tweetText", "", "");
        text.in_article = true;
        assert_eq!(check_click(&text), Ok(()));

        let mut composer_button = cand("toolBar", "button", "Add photos");
        composer_button.in_composer = true;
        assert_eq!(
            check_click(&composer_button),
            Err(Forbidden::ComposerButton)
        );
        let mut composer_input = cand("tweetTextarea_0", "textbox", "Post text");
        composer_input.in_composer = true;
        assert_eq!(check_click(&composer_input), Ok(()));
    }

    #[test]
    fn posts_and_what_holds_them_cannot_be_clicked() {
        let mut article = cand("tweet", "article", "");
        article.tag = "article".into();
        assert_eq!(check_click(&article), Err(Forbidden::Article));
        let mut cell = cand("cellInnerDiv", "", "");
        cell.contains_article = true;
        assert_eq!(check_click(&cell), Err(Forbidden::Article));
    }

    #[test]
    fn the_real_click_target_must_be_the_same_operable_element() {
        let mut link = cand("", "link", "Home");
        link.tag = "a".into();
        link.href_path = Some("/home".into());
        let mut ok = link.clone();
        ok.hit_target = Some(HitTarget::mirror(&ok));
        assert_eq!(super::check_click(&ok), Ok(()));

        // 中心に別の操作要素（記事の中のいいね）がある
        let mut other = ok.clone();
        other.hit_target = Some(HitTarget {
            tag: "button".into(),
            testid: "like".into(),
            role: "button".into(),
            in_article: true,
            ..HitTarget::default()
        });
        assert_eq!(super::check_click(&other), Err(Forbidden::HitTarget));
        // 当たり判定が取れない・iframe や shadow root 越し
        let mut none = ok.clone();
        none.hit_target = None;
        assert_eq!(super::check_click(&none), Err(Forbidden::HitTarget));
        let mut opaque = ok.clone();
        opaque.hit_target.as_mut().unwrap().opaque = true;
        assert_eq!(super::check_click(&opaque), Err(Forbidden::HitTarget));
        let mut frame = ok.clone();
        frame.hit_target.as_mut().unwrap().tag = "iframe".into();
        assert_eq!(super::check_click(&frame), Err(Forbidden::HitTarget));
        // 当たった先が記事
        let mut post = ok.clone();
        post.hit_target = Some(HitTarget {
            tag: "article".into(),
            role: "article".into(),
            ..HitTarget::default()
        });
        assert_eq!(super::check_click(&post), Err(Forbidden::Article));
    }

    #[test]
    fn the_click_target_is_rechecked_right_before_clicking() {
        let mut c = cand("", "link", "Home");
        c.hit_target = Some(HitTarget::mirror(&c));
        let same = c.hit_target.clone();
        assert_eq!(check_same_hit(&c, same.as_ref()), Ok(()));
        let mut moved = same.clone().unwrap();
        moved.testid = "like".into();
        assert_eq!(check_same_hit(&c, Some(&moved)), Err(Forbidden::HitTarget));
        assert_eq!(check_same_hit(&c, None), Err(Forbidden::HitTarget));
    }

    #[test]
    fn dialog_buttons_must_be_close_controls() {
        for (testid, name, allowed) in [
            ("", "Close", true),
            ("app-bar-close", "", true),
            ("", "今はしない", true),
            ("", "閉じる", true),
            ("", "Fermer", true),
            ("confirmationSheetCancel", "", true),
            ("", "Learn more", false),
            ("", "Turn on notifications", false),
            ("", "通知をオンにする", false),
            ("settingsToggle", "OK", false),
        ] {
            for sheet in [false, true] {
                let mut c = cand(testid, "button", name);
                c.in_dialog = !sheet;
                c.in_sheet = sheet;
                let expected = if allowed {
                    Ok(())
                } else {
                    Err(Forbidden::DialogButton)
                };
                assert_eq!(check_click(&c), expected, "{testid}/{name}");
            }
        }
        // ダイアログの外のボタンと、ダイアログの中の入力欄は対象外
        assert_eq!(check_click(&cand("", "button", "Learn more")), Ok(()));
        let mut field = cand("", "textbox", "Search");
        field.in_dialog = true;
        assert_eq!(check_click(&field), Ok(()));
    }

    #[test]
    fn outward_actions_are_blocked_in_every_language() {
        for name in [
            "ポストする",
            "リポスト",
            "いいね",
            "フォロー",
            "フォロー解除",
            "ブロック",
            "ミュート",
            "削除",
            "送信",
            "登録",
            "Antworten",
            "Gefällt mir",
            "Seguir",
            "Dejar de seguir",
            "Répondre",
            "Suivre",
            "팔로우",
            "답글",
            "Seguindo",
            "关注",
            "取消关注",
            "回覆",
            "跟隨",
            "@bob をフォロー",
            "@bob님 팔로우",
            "Seguir a @bob",
            "关注 @bob",
        ] {
            assert_eq!(
                check_click(&cand("", "button", name)),
                Err(Forbidden::Testid),
                "{name}"
            );
        }
    }

    #[test]
    fn block_mute_and_cancel_testids_are_blocked() {
        for id in [
            "1234-unblock",
            "1234-block",
            "1234-mute",
            "1234-unmute",
            "x-cancel",
        ] {
            assert!(is_forbidden_testid(id), "{id}");
        }
        assert!(!is_forbidden_testid("confirmationSheetCancel"));
    }

    #[test]
    fn destinations_are_checked() {
        let mut link = cand("", "link", "Home");
        link.href_path = Some("/home".into());
        assert_eq!(check_click(&link), Ok(()));
        for p in [
            "/settings",
            "/Settings/account",
            "/i/premium_sign_up",
            "/i/flow/login",
            "/messages/1",
            "/i/chat/123",
            "/i/lists/create",
            "/i/communities/create",
            "/compose/post",
            "/i/bookmarks",
            "/intent/tweet",
        ] {
            link.href_path = Some(p.into());
            assert_eq!(check_click(&link), Err(Forbidden::Destination), "{p}");
        }
        link.href_path = Some("/home".into());
        link.href_host = Some("example.com".into());
        assert_eq!(check_click(&link), Err(Forbidden::Destination));
        link.href_host = Some("javascript:".into());
        assert_eq!(check_click(&link), Err(Forbidden::Destination));
    }

    #[test]
    fn typing_rules() {
        let mut field = cand("SearchBox_Search_Input", "searchbox", "Search");
        assert_eq!(check_type(&field, "hello"), Ok(()));
        assert_eq!(check_type(&field, &"a".repeat(512)), Ok(()));
        assert_eq!(
            check_type(&field, &"a".repeat(513)),
            Err(Forbidden::TextInput)
        );
        // 数えるのは文字（バイトではない）
        assert_eq!(check_type(&field, &"あ".repeat(512)), Ok(()));
        field.hit = false;
        assert_eq!(check_type(&field, "x"), Err(Forbidden::TextInput));
        field.hit = true;
        field.input_type = "password".into();
        assert_eq!(check_type(&field, "x"), Err(Forbidden::TextInput));
        assert_eq!(
            check_type(&cand("", "button", "Go"), "x"),
            Err(Forbidden::TextInput)
        );
    }

    #[test]
    fn keys_and_locations() {
        for k in [
            "Escape",
            "Tab",
            "Shift+Tab",
            "ArrowDown",
            "PageUp",
            "Home",
            "End",
        ] {
            assert_eq!(check_key(k), Ok(()), "{k}");
        }
        for k in [
            "Enter",
            "Control+a",
            "Shift+Enter",
            "Meta",
            "a",
            "escape",
            "",
        ] {
            assert_eq!(check_key(k), Err(Forbidden::Key), "{k}");
        }
        assert_eq!(check_location("x.com", "/home"), Ok(()));
        assert_eq!(
            check_location("x.com", "/settings/profile"),
            Err(Forbidden::Location)
        );
        assert_eq!(
            check_location("example.com", "/home"),
            Err(Forbidden::Location)
        );
        assert_eq!(
            check_location("x.com.evil.test", "/home"),
            Err(Forbidden::Location)
        );
    }

    #[test]
    fn pressables_naming_an_action_without_a_handle_are_blocked() {
        for name in [
            "Follow all",
            "Join",
            "Leave community",
            "Subscribe to Premium",
            "Block all",
            "Beitreten",
            "Unirse",
            "Quitter la communauté",
            "Participar",
            "Sair da comunidade",
            "すべてフォロー",
            "フォローバック",
            "コミュニティに参加",
            "退出する",
            "가입하기",
            "加入社群",
            "退出社区",
            "全部追蹤",
            "12 Likes. Like",
            "3 reposts. Repost",
            "5 件のいいね。いいねする",
            "1.2万 いいね、いいね",
            "1.2K Reply",
            "Liked",
            "Reposted",
            "Bookmarked",
            "いいねする",
            "已喜欢",
            "Sair",
            "退出",
            "J’aime",
        ] {
            for role in ["button", "switch", "checkbox", "radio", "option"] {
                assert_eq!(
                    check_click(&cand("", role, name)),
                    Err(Forbidden::Testid),
                    "{role} {name}"
                );
            }
        }
    }

    #[test]
    fn names_that_only_resemble_an_action_stay_allowed() {
        for name in [
            "Posts",
            "12 Likes",
            "12 Posts. Media",
            "More",
            "Learn more",
            "Close",
            "Show more",
            "Followers",
            "Blocked accounts",
            "Passing",
            "フォロワー",
            "フォロー中のアカウント",
            "参加者",
            "关注者",
            "跟隨中的帳號",
        ] {
            assert_eq!(check_click(&cand("", "button", name)), Ok(()), "{name}");
        }
        for name in ["Following", "フォロー中", "Join", "Liked"] {
            assert_eq!(check_click(&cand("", "tab", name)), Ok(()), "{name}");
        }
        // タブの役割を持つ button 要素も、一覧を切り替えるだけ
        let mut tab = cand("", "tab", "Following");
        tab.tag = "button".into();
        assert_eq!(check_click(&tab), Ok(()));
    }

    /// `check_element` の分岐の隙間（アカウント項目の判定と、判定の優先順位）
    mod check_element {
        use super::*;

        fn in_sheet(mut c: Candidate) -> Candidate {
            c.in_sheet = true;
            c
        }

        fn in_dialog(mut c: Candidate) -> Candidate {
            c.in_dialog = true;
            c
        }

        #[test]
        fn a_sheet_link_with_a_handle_is_an_account_item() {
            let c = in_sheet(cand("UserCell", "link", "Bob @bob"));
            assert_eq!(check_click(&c), Err(Forbidden::Testid));
        }

        #[test]
        fn a_dialog_button_with_a_handle_is_an_account_item_not_a_dialog_button() {
            let c = in_dialog(cand("", "button", "Bob @bob"));
            assert_eq!(check_click(&c), Err(Forbidden::Testid));
        }

        #[test]
        fn a_menu_item_with_a_full_width_handle_is_an_account_item() {
            let c = cand("", "menuitem", "Bob ＠bob");
            assert_eq!(check_click(&c), Err(Forbidden::Testid));
        }

        #[test]
        fn a_radio_menu_item_naming_an_account_action_is_an_account_item() {
            let c = cand("", "menuitemradio", "Log out");
            assert_eq!(check_click(&c), Err(Forbidden::Testid));
        }

        #[test]
        fn a_link_naming_an_action_on_a_handle_is_an_account_item() {
            let c = cand("", "link", "Follow @bob");
            assert_eq!(check_click(&c), Err(Forbidden::Testid));
        }

        #[test]
        fn a_dialog_link_without_a_handle_is_not_an_account_item() {
            let c = in_dialog(cand("", "link", "Home"));
            assert_eq!(check_click(&c), Ok(()));
        }

        #[test]
        fn a_button_in_a_post_whose_name_is_forbidden_reports_the_name_first() {
            let mut c = cand("", "button", "Reply");
            c.in_article = true;
            assert_eq!(check_click(&c), Err(Forbidden::Testid));
        }

        #[test]
        fn a_tab_in_a_post_is_a_post_button() {
            let mut c = cand("", "tab", "Media");
            c.in_article = true;
            assert_eq!(check_click(&c), Err(Forbidden::ArticleButton));
        }

        #[test]
        fn a_link_in_a_post_is_not_a_post_button() {
            let mut c = cand("", "link", "Home");
            c.in_article = true;
            assert_eq!(check_click(&c), Ok(()));
        }

        #[test]
        fn a_search_box_in_the_composer_is_allowed() {
            let mut c = cand("", "searchbox", "Search");
            c.in_composer = true;
            assert_eq!(check_click(&c), Ok(()));
        }

        #[test]
        fn a_link_in_the_composer_is_a_composer_button() {
            let mut c = cand("", "link", "Home");
            c.in_composer = true;
            assert_eq!(check_click(&c), Err(Forbidden::ComposerButton));
        }

        #[test]
        fn a_menu_item_in_a_dialog_that_is_not_a_close_control() {
            let c = in_dialog(cand("", "menuitem", "Settings help"));
            assert_eq!(check_click(&c), Err(Forbidden::DialogButton));
        }

        #[test]
        fn a_dialog_button_with_a_close_name_in_upper_case_and_extra_spaces() {
            let c = in_dialog(cand("", "button", "  NOT   now "));
            assert_eq!(check_click(&c), Ok(()));
        }

        #[test]
        fn a_dialog_button_whose_testid_ends_with_dismiss() {
            let c = in_dialog(cand("sheetDismiss", "button", ""));
            assert_eq!(check_click(&c), Ok(()));
        }

        #[test]
        fn a_dialog_button_whose_testid_ends_with_back() {
            let c = in_dialog(cand("app-bar-back", "button", ""));
            assert_eq!(check_click(&c), Ok(()));
        }
    }

    mod find {
        use super::*;

        #[test]
        fn candidates_matching_every_condition_in_their_original_order() {
            let list = vec![
                cand("a", "button", "Close"),
                cand("b", "link", "Close"),
                cand("c", "button", "Close"),
            ];
            let found: Vec<&str> = find(&list, &Query::new().role("button"))
                .iter()
                .map(|c| c.testid.as_str())
                .collect();
            assert_eq!(found, vec!["a", "c"]);
        }

        #[test]
        fn a_query_with_no_conditions_matches_everything() {
            let list = vec![cand("a", "button", "x"), cand("b", "link", "y")];
            assert_eq!(find(&list, &Query::new()).len(), 2);
        }

        #[test]
        fn an_article_and_composer_region_filter() {
            let mut in_post = cand("a", "button", "Share");
            in_post.in_article = true;
            let mut in_composer = cand("b", "button", "Share");
            in_composer.in_composer = true;
            let list = vec![in_post, in_composer, cand("c", "button", "Share")];
            let found: Vec<&str> = find(&list, &Query::new().in_article(true))
                .iter()
                .map(|c| c.testid.as_str())
                .collect();
            assert_eq!(found, vec!["a"]);
        }
    }
}
