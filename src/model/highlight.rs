//! Code colours for the preview.
//!
//! A small built-in highlighter for the same language set
//! highlight.js's common bundle registers (36 languages, aliases
//! included), with
//! the same five roles the stylesheet colours: keyword (and
//! built-ins, tags), string, number (and literals), comment, and
//! function or type name (and attributes, variables, keys).
//!
//! One deliberate difference from 1.1.0: function and class names
//! are coloured in every language. In 1.1.0 the sanitiser stripped
//! the `hljs-title function_` class, so those names silently lost
//! their colour in about half the languages (crosscheck D2); the
//! role exists for them, so 2.0.0 uses it.
//!
//! Unknown language: no ranges (plain text), as in 1.1.0.

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Role {
    Keyword,
    String,
    Number,
    Comment,
    Function,
}

/// The 36 registered languages and their aliases, from the
/// highlight.js 11.12 common bundle.
const LANGUAGES: &[(&str, &[&str])] = &[
    (
        "xml",
        &[
            "html", "xhtml", "rss", "atom", "xjb", "xsd", "xsl", "plist", "wsf", "svg",
        ],
    ),
    ("bash", &["sh", "zsh"]),
    ("c", &["h"]),
    ("cpp", &["cc", "c++", "h++", "hpp", "hh", "hxx", "cxx"]),
    ("csharp", &["cs", "c#"]),
    ("css", &[]),
    ("markdown", &["md", "mkdown", "mkd"]),
    ("diff", &["patch"]),
    ("ruby", &["rb", "gemspec", "podspec", "thor", "irb"]),
    ("go", &["golang"]),
    ("graphql", &["gql"]),
    ("ini", &["toml"]),
    ("java", &["jsp"]),
    ("javascript", &["js", "jsx", "mjs", "cjs"]),
    ("json", &["jsonc", "json5"]),
    ("kotlin", &["kt", "kts", "ktm", "ktx"]),
    ("less", &[]),
    ("lua", &["pluto"]),
    ("makefile", &["mk", "mak", "make"]),
    ("perl", &["pl", "pm"]),
    (
        "objectivec",
        &["mm", "objc", "obj-c", "obj-c++", "objective-c++"],
    ),
    ("php", &[]),
    ("php-template", &[]),
    ("plaintext", &["text", "txt"]),
    ("python", &["py", "gyp", "ipython"]),
    ("python-repl", &["pycon"]),
    ("r", &[]),
    ("rust", &["rs"]),
    ("scss", &[]),
    ("shell", &["console", "shellsession"]),
    ("sql", &[]),
    ("swift", &[]),
    ("yaml", &["yml"]),
    ("typescript", &["ts", "tsx", "mts", "cts"]),
    ("vbnet", &["vb"]),
    ("wasm", &[]),
];

/// The canonical language for a fence label (case-insensitive, first
/// word only — the label rule 1.1.0's marked-highlight used), or
/// `None` for an unknown language.
pub fn canonical_language(lang: &str) -> Option<&'static str> {
    let label = lang.split_whitespace().next().unwrap_or("").to_lowercase();
    LANGUAGES.iter().find_map(|(name, aliases)| {
        if *name == label || aliases.contains(&label.as_str()) {
            Some(*name)
        } else {
            None
        }
    })
}

/// Highlight `code` as `lang`: sorted, non-overlapping byte ranges
/// with their roles. Unknown language (or plaintext): empty.
pub fn highlight(code: &str, lang: &str) -> Vec<(usize, usize, Role)> {
    let Some(lang) = canonical_language(lang) else {
        return Vec::new();
    };
    let mut out = match lang {
        "plaintext" => Vec::new(),
        "xml" => highlight_xml(code, 0),
        "php-template" => highlight_php_template(code),
        "diff" => highlight_diff(code),
        "markdown" => highlight_markdown(code),
        "css" | "less" | "scss" => highlight_css(code, lang),
        "json" => highlight_json(code),
        "ini" => highlight_ini(code),
        "yaml" => highlight_yaml(code),
        "makefile" => highlight_makefile(code),
        "shell" => highlight_shell(code),
        "python-repl" => highlight_python_repl(code),
        _ => scan(code, &config(lang)),
    };
    out.sort();
    // No range may point outside the code or into the middle of
    // a character, whatever a sub-highlighter produced.
    out.retain(|(s, e, _)| {
        s < e && *e <= code.len() && code.is_char_boundary(*s) && code.is_char_boundary(*e)
    });
    // Merge adjacent ranges of the same role; drop overlaps.
    let mut merged: Vec<(usize, usize, Role)> = Vec::with_capacity(out.len());
    for range in out {
        if let Some(last) = merged.last_mut() {
            if range.0 < last.1 {
                continue;
            }
            if range.0 == last.1 && range.2 == last.2 {
                last.1 = range.1;
                continue;
            }
        }
        merged.push(range);
    }
    merged
}

// ---------------------------------------------------------------------------
// Generic scanner
// ---------------------------------------------------------------------------

struct Config {
    line_comments: &'static [&'static str],
    block_comments: &'static [(&'static str, &'static str)],
    /// Quote characters that start a string.
    quotes: &'static str,
    /// Backslash escapes inside strings.
    escapes: bool,
    /// Triple-quoted strings (Python).
    triple_quotes: bool,
    keywords: &'static [&'static str],
    /// Built-ins and types: the keyword colour in 1.1.0.
    builtins: &'static [&'static str],
    /// Literals: the number colour.
    literals: &'static [&'static str],
    case_insensitive: bool,
    /// Capitalized identifiers are type names.
    types: bool,
    /// `$name` / `@name` variables.
    dollar_vars: bool,
    /// `#name` symbols / preprocessor lines.
    hash: Hash,
    /// Identifiers may contain `-` (CSS, Lisp-likes, YAML-ish).
    ident_dash: bool,
    /// Block comments nest (Rust, Kotlin, Swift).
    nested_block_comments: bool,
    /// `'a` is a lifetime, not the start of a string (Rust).
    lifetimes: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Hash {
    None,
    /// `#include ...` to end of line is a keyword (C family).
    Preprocessor,
    /// `:symbol` and `#` comments are handled elsewhere (Ruby).
    Symbol,
}

const fn base() -> Config {
    Config {
        line_comments: &["//"],
        block_comments: &[("/*", "*/")],
        quotes: "\"'",
        escapes: true,
        triple_quotes: false,
        keywords: &[],
        builtins: &[],
        literals: &["true", "false", "null"],
        case_insensitive: false,
        types: true,
        dollar_vars: false,
        hash: Hash::None,
        ident_dash: false,
        nested_block_comments: false,
        lifetimes: false,
    }
}

fn config(lang: &str) -> Config {
    match lang {
        "bash" => Config {
            line_comments: &["#"],
            block_comments: &[],
            quotes: "\"'`",
            keywords: &[
                "if", "then", "else", "elif", "fi", "for", "while", "until", "do", "done", "case",
                "esac", "function", "return", "break", "continue", "in", "local", "export",
                "readonly", "declare", "typeset", "set", "unset", "shift", "source", "alias",
                "unalias", "trap", "eval", "exec", "exit", "select", "time", "coproc", "let",
            ],
            builtins: &[
                "echo",
                "printf",
                "read",
                "cd",
                "pwd",
                "test",
                "true",
                "false",
                "kill",
                "wait",
                "jobs",
                "fg",
                "bg",
                "history",
                "type",
                "hash",
                "bind",
                "builtin",
                "command",
                "enable",
                "help",
                "logout",
                "mapfile",
                "readarray",
                "suspend",
                "times",
                "umask",
                "ulimit",
                "getopts",
                "pushd",
                "popd",
                "dirs",
                "disown",
                "fc",
                "shopt",
                "compgen",
                "complete",
                "compopt",
            ],
            literals: &[],
            types: false,
            dollar_vars: true,
            ..base()
        },
        "c" | "cpp" | "objectivec" => Config {
            keywords: &[
                "auto",
                "break",
                "case",
                "char",
                "const",
                "continue",
                "default",
                "do",
                "double",
                "else",
                "enum",
                "extern",
                "float",
                "for",
                "goto",
                "if",
                "inline",
                "int",
                "long",
                "register",
                "restrict",
                "return",
                "short",
                "signed",
                "sizeof",
                "static",
                "struct",
                "switch",
                "typedef",
                "union",
                "unsigned",
                "void",
                "volatile",
                "while",
                "_Bool",
                "_Complex",
                "class",
                "namespace",
                "template",
                "typename",
                "public",
                "private",
                "protected",
                "virtual",
                "override",
                "final",
                "friend",
                "operator",
                "new",
                "delete",
                "this",
                "throw",
                "try",
                "catch",
                "noexcept",
                "constexpr",
                "consteval",
                "constinit",
                "concept",
                "requires",
                "co_await",
                "co_return",
                "co_yield",
                "nullptr",
                "bool",
                "wchar_t",
                "char8_t",
                "char16_t",
                "char32_t",
                "static_cast",
                "dynamic_cast",
                "const_cast",
                "reinterpret_cast",
                "using",
                "mutable",
                "explicit",
                "export",
                "asm",
                "synchronized",
                "atomic",
                "nonatomic",
                "strong",
                "weak",
                "copy",
                "assign",
                "retain",
                "readonly",
                "readwrite",
                "getter",
                "setter",
                "synthesize",
                "dynamic",
                "implementation",
                "interface",
                "protocol",
                "end",
                "property",
                "selector",
                "encode",
                "autoreleasepool",
                "synchronized",
                "try",
                "catch",
                "finally",
                "throw",
                "import",
                "include",
                "define",
                "undef",
                "ifdef",
                "ifndef",
                "endif",
                "pragma",
            ],
            builtins: &[
                "printf",
                "scanf",
                "malloc",
                "calloc",
                "realloc",
                "free",
                "strlen",
                "strcpy",
                "strcmp",
                "memcpy",
                "memset",
                "size_t",
                "ssize_t",
                "int8_t",
                "int16_t",
                "int32_t",
                "int64_t",
                "uint8_t",
                "uint16_t",
                "uint32_t",
                "uint64_t",
                "FILE",
                "NULL",
                "stdout",
                "stdin",
                "stderr",
                "std",
                "string",
                "vector",
                "map",
                "set",
                "list",
                "pair",
                "cout",
                "cin",
                "endl",
                "NSString",
                "NSInteger",
                "NSUInteger",
                "BOOL",
                "YES",
                "NO",
                "nil",
                "self",
                "super",
            ],
            literals: &["true", "false", "nullptr", "NULL", "YES", "NO", "nil"],
            hash: Hash::Preprocessor,
            ..base()
        },
        "csharp" => Config {
            keywords: &[
                "abstract",
                "as",
                "base",
                "bool",
                "break",
                "byte",
                "case",
                "catch",
                "char",
                "checked",
                "class",
                "const",
                "continue",
                "decimal",
                "default",
                "delegate",
                "do",
                "double",
                "else",
                "enum",
                "event",
                "explicit",
                "extern",
                "finally",
                "fixed",
                "float",
                "for",
                "foreach",
                "goto",
                "if",
                "implicit",
                "in",
                "int",
                "interface",
                "internal",
                "is",
                "lock",
                "long",
                "namespace",
                "new",
                "object",
                "operator",
                "out",
                "override",
                "params",
                "private",
                "protected",
                "public",
                "readonly",
                "ref",
                "return",
                "sbyte",
                "sealed",
                "short",
                "sizeof",
                "stackalloc",
                "static",
                "string",
                "struct",
                "switch",
                "this",
                "throw",
                "try",
                "typeof",
                "uint",
                "ulong",
                "unchecked",
                "unsafe",
                "ushort",
                "using",
                "var",
                "virtual",
                "void",
                "volatile",
                "while",
                "async",
                "await",
                "record",
                "init",
                "where",
                "when",
                "yield",
                "get",
                "set",
                "add",
                "remove",
                "value",
                "dynamic",
                "global",
                "partial",
                "nint",
                "nuint",
                "required",
                "scoped",
                "file",
            ],
            builtins: &[
                "Console",
                "String",
                "Int32",
                "Int64",
                "Boolean",
                "Object",
                "List",
                "Dictionary",
                "Task",
                "IEnumerable",
                "IDisposable",
            ],
            ..base()
        },
        "go" => Config {
            quotes: "\"'`",
            keywords: &[
                "break",
                "case",
                "chan",
                "const",
                "continue",
                "default",
                "defer",
                "else",
                "fallthrough",
                "for",
                "func",
                "go",
                "goto",
                "if",
                "import",
                "interface",
                "map",
                "package",
                "range",
                "return",
                "select",
                "struct",
                "switch",
                "type",
                "var",
            ],
            builtins: &[
                "append",
                "cap",
                "close",
                "complex",
                "copy",
                "delete",
                "imag",
                "len",
                "make",
                "new",
                "panic",
                "print",
                "println",
                "real",
                "recover",
                "string",
                "int",
                "int8",
                "int16",
                "int32",
                "int64",
                "uint",
                "uint8",
                "uint16",
                "uint32",
                "uint64",
                "float32",
                "float64",
                "bool",
                "byte",
                "rune",
                "error",
                "any",
                "comparable",
            ],
            literals: &["true", "false", "nil", "iota"],
            ..base()
        },
        "graphql" => Config {
            line_comments: &["#"],
            block_comments: &[],
            quotes: "\"",
            keywords: &[
                "query",
                "mutation",
                "subscription",
                "fragment",
                "on",
                "type",
                "input",
                "enum",
                "interface",
                "union",
                "scalar",
                "schema",
                "directive",
                "extend",
                "implements",
                "repeatable",
            ],
            builtins: &["String", "Int", "Float", "Boolean", "ID"],
            dollar_vars: true,
            ..base()
        },
        "java" => Config {
            keywords: &[
                "abstract",
                "assert",
                "boolean",
                "break",
                "byte",
                "case",
                "catch",
                "char",
                "class",
                "const",
                "continue",
                "default",
                "do",
                "double",
                "else",
                "enum",
                "extends",
                "final",
                "finally",
                "float",
                "for",
                "goto",
                "if",
                "implements",
                "import",
                "instanceof",
                "int",
                "interface",
                "long",
                "native",
                "new",
                "package",
                "private",
                "protected",
                "public",
                "return",
                "short",
                "static",
                "strictfp",
                "super",
                "switch",
                "synchronized",
                "this",
                "throw",
                "throws",
                "transient",
                "try",
                "void",
                "volatile",
                "while",
                "var",
                "record",
                "sealed",
                "permits",
                "yield",
            ],
            builtins: &[
                "String",
                "Object",
                "System",
                "Math",
                "Integer",
                "Long",
                "Double",
                "Boolean",
                "List",
                "Map",
                "Set",
                "Optional",
                "Override",
                "Deprecated",
                "SuppressWarnings",
            ],
            ..base()
        },
        "javascript" | "typescript" => Config {
            quotes: "\"'`",
            keywords: &[
                "break",
                "case",
                "catch",
                "class",
                "const",
                "continue",
                "debugger",
                "default",
                "delete",
                "do",
                "else",
                "export",
                "extends",
                "finally",
                "for",
                "function",
                "if",
                "import",
                "in",
                "instanceof",
                "new",
                "return",
                "super",
                "switch",
                "this",
                "throw",
                "try",
                "typeof",
                "var",
                "void",
                "while",
                "with",
                "yield",
                "let",
                "static",
                "await",
                "async",
                "of",
                "get",
                "set",
                "from",
                "as",
                "is",
                "keyof",
                "readonly",
                "infer",
                "namespace",
                "module",
                "declare",
                "abstract",
                "implements",
                "private",
                "protected",
                "public",
                "override",
                "type",
                "interface",
                "enum",
                "satisfies",
                "out",
                "accessor",
            ],
            builtins: &[
                "console",
                "window",
                "document",
                "Math",
                "JSON",
                "Promise",
                "Array",
                "Object",
                "String",
                "Number",
                "Boolean",
                "Symbol",
                "BigInt",
                "Map",
                "Set",
                "WeakMap",
                "WeakSet",
                "Date",
                "RegExp",
                "Error",
                "parseInt",
                "parseFloat",
                "isNaN",
                "isFinite",
                "encodeURIComponent",
                "decodeURIComponent",
                "setTimeout",
                "setInterval",
                "clearTimeout",
                "clearInterval",
                "require",
                "module",
                "exports",
                "process",
                "Buffer",
                "globalThis",
                "undefined",
                "NaN",
                "Infinity",
                "string",
                "number",
                "boolean",
                "any",
                "unknown",
                "never",
                "object",
                "bigint",
                "symbol",
            ],
            literals: &["true", "false", "null", "undefined", "NaN", "Infinity"],
            ..base()
        },
        "kotlin" => Config {
            block_comments: &[("/*", "*/")],
            nested_block_comments: true,
            keywords: &[
                "as",
                "break",
                "class",
                "continue",
                "do",
                "else",
                "false",
                "for",
                "fun",
                "if",
                "in",
                "interface",
                "is",
                "null",
                "object",
                "package",
                "return",
                "super",
                "this",
                "throw",
                "true",
                "try",
                "typealias",
                "typeof",
                "val",
                "var",
                "when",
                "while",
                "by",
                "catch",
                "constructor",
                "delegate",
                "dynamic",
                "field",
                "file",
                "finally",
                "get",
                "import",
                "init",
                "param",
                "property",
                "receiver",
                "set",
                "setparam",
                "where",
                "actual",
                "abstract",
                "annotation",
                "companion",
                "const",
                "crossinline",
                "data",
                "enum",
                "expect",
                "external",
                "final",
                "infix",
                "inline",
                "inner",
                "internal",
                "lateinit",
                "noinline",
                "open",
                "operator",
                "out",
                "override",
                "private",
                "protected",
                "public",
                "reified",
                "sealed",
                "suspend",
                "tailrec",
                "vararg",
                "it",
            ],
            builtins: &[
                "String", "Int", "Long", "Double", "Float", "Boolean", "Char", "Byte", "Short",
                "Unit", "Any", "Nothing", "List", "Map", "Set", "Array", "println", "print",
                "listOf", "mapOf", "setOf",
            ],
            ..base()
        },
        "lua" => Config {
            line_comments: &["--"],
            block_comments: &[("--[[", "]]")],
            quotes: "\"'",
            keywords: &[
                "and", "break", "do", "else", "elseif", "end", "false", "for", "function", "goto",
                "if", "in", "local", "nil", "not", "or", "repeat", "return", "then", "true",
                "until", "while",
            ],
            builtins: &[
                "print",
                "pairs",
                "ipairs",
                "tostring",
                "tonumber",
                "type",
                "pcall",
                "xpcall",
                "error",
                "assert",
                "require",
                "select",
                "rawget",
                "rawset",
                "rawequal",
                "rawlen",
                "setmetatable",
                "getmetatable",
                "next",
                "load",
                "loadstring",
                "dofile",
                "collectgarbage",
                "string",
                "table",
                "math",
                "io",
                "os",
                "coroutine",
                "utf8",
                "debug",
                "package",
                "arg",
                "_G",
                "_VERSION",
            ],
            literals: &["true", "false", "nil"],
            types: false,
            ..base()
        },
        "perl" => Config {
            line_comments: &["#"],
            block_comments: &[("=begin", "=cut"), ("=pod", "=cut")],
            keywords: &[
                "my",
                "our",
                "local",
                "sub",
                "return",
                "if",
                "elsif",
                "else",
                "unless",
                "while",
                "until",
                "for",
                "foreach",
                "next",
                "last",
                "redo",
                "goto",
                "die",
                "warn",
                "use",
                "package",
                "require",
                "BEGIN",
                "END",
                "given",
                "when",
                "default",
                "say",
                "state",
                "bless",
                "ref",
                "defined",
                "undef",
                "wantarray",
                "caller",
                "eval",
                "do",
            ],
            builtins: &[
                "print", "printf", "sprintf", "push", "pop", "shift", "unshift", "split", "join",
                "map", "grep", "sort", "keys", "values", "each", "exists", "delete", "length",
                "substr", "index", "rindex", "lc", "uc", "chomp", "chop", "open", "close", "read",
                "scalar", "reverse", "splice", "tied", "tie",
            ],
            literals: &["undef"],
            types: false,
            dollar_vars: true,
            ..base()
        },
        "php" => Config {
            line_comments: &["//", "#"],
            keywords: &[
                "abstract",
                "and",
                "array",
                "as",
                "break",
                "callable",
                "case",
                "catch",
                "class",
                "clone",
                "const",
                "continue",
                "declare",
                "default",
                "do",
                "echo",
                "else",
                "elseif",
                "empty",
                "enddeclare",
                "endfor",
                "endforeach",
                "endif",
                "endswitch",
                "endwhile",
                "enum",
                "extends",
                "final",
                "finally",
                "fn",
                "for",
                "foreach",
                "function",
                "global",
                "goto",
                "if",
                "implements",
                "include",
                "include_once",
                "instanceof",
                "insteadof",
                "interface",
                "isset",
                "list",
                "match",
                "namespace",
                "new",
                "or",
                "print",
                "private",
                "protected",
                "public",
                "readonly",
                "require",
                "require_once",
                "return",
                "static",
                "switch",
                "throw",
                "trait",
                "try",
                "unset",
                "use",
                "var",
                "while",
                "xor",
                "yield",
                "from",
                "parent",
                "self",
                "this",
            ],
            builtins: &[
                "int",
                "float",
                "string",
                "bool",
                "array",
                "object",
                "mixed",
                "void",
                "iterable",
                "count",
                "strlen",
                "array_map",
                "array_filter",
                "implode",
                "explode",
                "isset",
            ],
            dollar_vars: true,
            ..base()
        },
        "python" => Config {
            line_comments: &["#"],
            block_comments: &[],
            quotes: "\"'",
            triple_quotes: true,
            keywords: &[
                "False", "None", "True", "and", "as", "assert", "async", "await", "break", "class",
                "continue", "def", "del", "elif", "else", "except", "finally", "for", "from",
                "global", "if", "import", "in", "is", "lambda", "nonlocal", "not", "or", "pass",
                "raise", "return", "try", "while", "with", "yield", "match", "case",
            ],
            builtins: &[
                "print",
                "len",
                "range",
                "str",
                "int",
                "float",
                "bool",
                "list",
                "dict",
                "set",
                "tuple",
                "type",
                "isinstance",
                "open",
                "super",
                "self",
                "cls",
                "enumerate",
                "zip",
                "map",
                "filter",
                "sorted",
                "reversed",
                "sum",
                "min",
                "max",
                "abs",
                "repr",
                "id",
                "hash",
                "input",
                "bytes",
                "bytearray",
                "object",
                "Exception",
                "ValueError",
                "TypeError",
                "KeyError",
                "IndexError",
                "RuntimeError",
            ],
            literals: &["True", "False", "None"],
            ..base()
        },
        "r" => Config {
            line_comments: &["#"],
            block_comments: &[],
            keywords: &[
                "if", "else", "repeat", "while", "function", "for", "in", "next", "break",
                "return", "library", "require", "attach", "detach", "source", "setwd",
            ],
            builtins: &[
                "c",
                "list",
                "data.frame",
                "matrix",
                "vector",
                "length",
                "nrow",
                "ncol",
                "dim",
                "names",
                "colnames",
                "rownames",
                "summary",
                "str",
                "head",
                "tail",
                "print",
                "cat",
                "paste",
                "paste0",
                "sprintf",
                "mean",
                "median",
                "sd",
                "var",
                "sum",
                "min",
                "max",
                "range",
                "sort",
                "order",
                "unique",
                "table",
                "plot",
                "ggplot",
                "aes",
                "geom_point",
            ],
            literals: &["TRUE", "FALSE", "NULL", "NA", "NaN", "Inf"],
            types: false,
            ident_dash: false,
            ..base()
        },
        "ruby" => Config {
            line_comments: &["#"],
            block_comments: &[("=begin", "=end")],
            keywords: &[
                "alias",
                "and",
                "begin",
                "BEGIN",
                "break",
                "case",
                "class",
                "def",
                "defined",
                "do",
                "else",
                "elsif",
                "end",
                "END",
                "ensure",
                "for",
                "if",
                "in",
                "module",
                "next",
                "not",
                "or",
                "redo",
                "rescue",
                "retry",
                "return",
                "self",
                "super",
                "then",
                "undef",
                "unless",
                "until",
                "when",
                "while",
                "yield",
                "require",
                "require_relative",
                "include",
                "extend",
                "attr_accessor",
                "attr_reader",
                "attr_writer",
                "lambda",
                "proc",
                "raise",
                "private",
                "protected",
                "public",
            ],
            builtins: &[
                "puts",
                "print",
                "p",
                "gets",
                "chomp",
                "to_s",
                "to_i",
                "to_f",
                "to_a",
                "to_h",
                "length",
                "size",
                "count",
                "map",
                "select",
                "reject",
                "each",
                "times",
                "new",
                "initialize",
                "nil",
                "true",
                "false",
                "String",
                "Integer",
                "Float",
                "Array",
                "Hash",
                "Symbol",
                "Object",
                "Kernel",
            ],
            dollar_vars: true,
            hash: Hash::Symbol,
            ..base()
        },
        "rust" => Config {
            keywords: &[
                "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else",
                "enum", "extern", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod",
                "move", "mut", "pub", "ref", "return", "self", "Self", "static", "struct", "super",
                "trait", "type", "unsafe", "use", "where", "while", "gen",
            ],
            builtins: &[
                "Some", "None", "Ok", "Err", "str", "bool", "char", "i8", "i16", "i32", "i64",
                "i128", "isize", "u8", "u16", "u32", "u64", "u128", "usize", "f32", "f64",
            ],
            literals: &["true", "false"],
            nested_block_comments: true,
            lifetimes: true,
            ..base()
        },
        "sql" => Config {
            line_comments: &["--"],
            quotes: "'\"`",
            escapes: false,
            keywords: &[
                "select",
                "from",
                "where",
                "insert",
                "into",
                "values",
                "update",
                "set",
                "delete",
                "create",
                "table",
                "drop",
                "alter",
                "add",
                "column",
                "index",
                "view",
                "join",
                "left",
                "right",
                "inner",
                "outer",
                "full",
                "cross",
                "on",
                "group",
                "by",
                "order",
                "having",
                "limit",
                "offset",
                "union",
                "all",
                "distinct",
                "as",
                "and",
                "or",
                "not",
                "null",
                "is",
                "in",
                "exists",
                "between",
                "like",
                "case",
                "when",
                "then",
                "else",
                "end",
                "primary",
                "key",
                "foreign",
                "references",
                "unique",
                "check",
                "default",
                "constraint",
                "begin",
                "commit",
                "rollback",
                "transaction",
                "grant",
                "revoke",
                "truncate",
                "replace",
                "returning",
                "with",
                "recursive",
                "over",
                "partition",
                "window",
                "filter",
                "asc",
                "desc",
                "nulls",
                "first",
                "last",
            ],
            builtins: &[
                "count",
                "sum",
                "avg",
                "min",
                "max",
                "coalesce",
                "nullif",
                "cast",
                "extract",
                "now",
                "current_timestamp",
                "current_date",
                "upper",
                "lower",
                "length",
                "trim",
                "substring",
                "concat",
                "round",
                "abs",
                "row_number",
                "rank",
                "dense_rank",
            ],
            literals: &["true", "false", "null"],
            case_insensitive: true,
            types: false,
            ..base()
        },
        "swift" => Config {
            nested_block_comments: true,
            keywords: &[
                "associatedtype",
                "class",
                "deinit",
                "enum",
                "extension",
                "fileprivate",
                "func",
                "import",
                "init",
                "inout",
                "internal",
                "let",
                "open",
                "operator",
                "private",
                "precedencegroup",
                "protocol",
                "public",
                "rethrows",
                "static",
                "struct",
                "subscript",
                "typealias",
                "var",
                "break",
                "case",
                "continue",
                "default",
                "defer",
                "do",
                "else",
                "fallthrough",
                "for",
                "guard",
                "if",
                "in",
                "repeat",
                "return",
                "switch",
                "where",
                "while",
                "as",
                "Any",
                "catch",
                "false",
                "is",
                "nil",
                "super",
                "self",
                "Self",
                "throw",
                "throws",
                "true",
                "try",
                "async",
                "await",
                "actor",
                "some",
                "any",
                "weak",
                "unowned",
                "lazy",
                "mutating",
                "nonmutating",
                "optional",
                "required",
                "convenience",
                "dynamic",
                "final",
                "override",
                "indirect",
            ],
            builtins: &[
                "String",
                "Int",
                "Double",
                "Float",
                "Bool",
                "Array",
                "Dictionary",
                "Set",
                "Optional",
                "print",
                "debugPrint",
            ],
            literals: &["true", "false", "nil"],
            ..base()
        },
        "vbnet" => Config {
            line_comments: &["'"],
            block_comments: &[],
            quotes: "\"",
            escapes: false,
            keywords: &[
                "addhandler",
                "addressof",
                "alias",
                "and",
                "andalso",
                "as",
                "boolean",
                "byref",
                "byte",
                "byval",
                "call",
                "case",
                "catch",
                "cbool",
                "cbyte",
                "cchar",
                "cdate",
                "cdbl",
                "cdec",
                "char",
                "cint",
                "class",
                "clng",
                "cobj",
                "const",
                "continue",
                "csbyte",
                "cshort",
                "csng",
                "cstr",
                "ctype",
                "cuint",
                "culng",
                "cushort",
                "date",
                "decimal",
                "declare",
                "default",
                "delegate",
                "dim",
                "directcast",
                "do",
                "double",
                "each",
                "else",
                "elseif",
                "end",
                "endif",
                "enum",
                "erase",
                "error",
                "event",
                "exit",
                "false",
                "finally",
                "for",
                "friend",
                "function",
                "get",
                "gettype",
                "getxmlnamespace",
                "global",
                "gosub",
                "goto",
                "handles",
                "if",
                "implements",
                "imports",
                "in",
                "inherits",
                "integer",
                "interface",
                "is",
                "isnot",
                "let",
                "lib",
                "like",
                "long",
                "loop",
                "me",
                "mod",
                "module",
                "mustinherit",
                "mustoverride",
                "mybase",
                "myclass",
                "namespace",
                "narrowing",
                "new",
                "next",
                "not",
                "nothing",
                "notinheritable",
                "notoverridable",
                "object",
                "of",
                "on",
                "operator",
                "option",
                "optional",
                "or",
                "orelse",
                "overloads",
                "overridable",
                "overrides",
                "paramarray",
                "partial",
                "private",
                "property",
                "protected",
                "public",
                "raiseevent",
                "readonly",
                "redim",
                "rem",
                "removehandler",
                "resume",
                "return",
                "sbyte",
                "select",
                "set",
                "shadows",
                "shared",
                "short",
                "single",
                "static",
                "step",
                "stop",
                "string",
                "structure",
                "sub",
                "synclock",
                "then",
                "throw",
                "to",
                "true",
                "try",
                "trycast",
                "typeof",
                "uinteger",
                "ulong",
                "ushort",
                "using",
                "variant",
                "wend",
                "when",
                "while",
                "widening",
                "with",
                "withevents",
                "writeonly",
                "xor",
                "async",
                "await",
                "iterator",
                "yield",
            ],
            literals: &["true", "false", "nothing"],
            case_insensitive: true,
            ..base()
        },
        "wasm" => Config {
            line_comments: &[";;"],
            block_comments: &[("(;", ";)")],
            quotes: "\"",
            keywords: &[
                "module",
                "func",
                "param",
                "result",
                "local",
                "global",
                "memory",
                "table",
                "import",
                "export",
                "start",
                "elem",
                "data",
                "type",
                "call",
                "call_indirect",
                "return",
                "if",
                "then",
                "else",
                "block",
                "loop",
                "br",
                "br_if",
                "br_table",
                "unreachable",
                "nop",
                "drop",
                "select",
                "local.get",
                "local.set",
                "local.tee",
                "global.get",
                "global.set",
                "i32.load",
                "i64.load",
                "f32.load",
                "f64.load",
                "i32.store",
                "i64.store",
                "f32.store",
                "f64.store",
                "i32.const",
                "i64.const",
                "f32.const",
                "f64.const",
                "i32.add",
                "i32.sub",
                "i32.mul",
                "i64.add",
                "f32.add",
                "f64.add",
                "memory.grow",
                "memory.size",
                "mut",
                "ref.null",
                "ref.func",
            ],
            builtins: &["i32", "i64", "f32", "f64", "v128", "funcref", "externref"],
            literals: &[],
            types: false,
            dollar_vars: true,
            ident_dash: true,
            ..base()
        },
        _ => base(),
    }
}

fn is_ident_start(c: char) -> bool {
    c.is_alphabetic() || c == '_' || c == '$'
}
fn is_ident_char(c: char, dash: bool) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$' || (dash && c == '-')
}

/// Scan a string starting at the quote at `start`; returns the end
/// (past the closing quote, or end of line/input).
fn scan_string(code: &str, start: usize, cfg: &Config) -> usize {
    let bytes = code.as_bytes();
    let quote = bytes[start];
    if cfg.triple_quotes && code[start..].starts_with(&format!("{0}{0}{0}", quote as char)) {
        let delim = &code[start..start + 3];
        return match code[start + 3..].find(delim) {
            Some(i) => start + 3 + i + 3,
            None => code.len(),
        };
    }
    let mut i = start + 1;
    while i < code.len() {
        let b = bytes[i];
        if cfg.escapes && b == b'\\' {
            i += 2;
            continue;
        }
        if b == quote {
            // Doubled quote inside a no-escape string (SQL, VB).
            if !cfg.escapes && bytes.get(i + 1) == Some(&quote) {
                i += 2;
                continue;
            }
            return i + 1;
        }
        if b == b'\n' && quote != b'`' {
            return i;
        }
        i += 1;
    }
    code.len()
}

/// A Rust char literal at `start` (`'a'`, `'\\n'`, `'\\u{1F600}'`):
/// the end past the closing quote, or `None` when this `'` opens
/// a lifetime instead.
fn scan_char_literal(code: &str, start: usize) -> Option<usize> {
    let rest = &code[start + 1..];
    let mut chars = rest.char_indices();
    let (_, first) = chars.next()?;
    if first == '\\' {
        // Escape: \n, \', \\, \x41, \u{...} — scan to the
        // closing quote, bounded so a lifetime never matches.
        let mut end = start + 2;
        for (j, ch) in rest[1..].char_indices() {
            if ch == '\'' {
                return Some(start + 2 + j + 1);
            }
            if ch == '\n' || j > 12 {
                return None;
            }
            end = start + 2 + j + ch.len_utf8();
        }
        let _ = end;
        return None;
    }
    if first == '\'' || first == '\n' {
        return None;
    }
    // One character, then the closing quote.
    let after = start + 1 + first.len_utf8();
    if code[after..].starts_with('\'') {
        Some(after + 1)
    } else {
        None
    }
}

fn scan_number(code: &str, start: usize) -> usize {
    let bytes = code.as_bytes();
    let mut i = start;
    if bytes[i] == b'0'
        && matches!(
            bytes.get(i + 1),
            Some(b'x' | b'X' | b'o' | b'O' | b'b' | b'B')
        )
    {
        i += 2;
        while i < code.len()
            && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'.')
        {
            i += 1;
        }
        return i;
    }
    while i < code.len() {
        let b = bytes[i];
        if b.is_ascii_digit()
            || b == b'_'
            || (b == b'.' && bytes.get(i + 1).is_some_and(|n| n.is_ascii_digit()))
        {
            i += 1;
        } else if matches!(b, b'e' | b'E')
            && bytes
                .get(i + 1)
                .is_some_and(|n| n.is_ascii_digit() || *n == b'+' || *n == b'-')
        {
            i += 2;
        } else {
            break;
        }
    }
    // Suffix letters (1u, 1.0f, 10L, 1e5f).
    while i < code.len() && bytes[i].is_ascii_alphabetic() {
        i += 1;
    }
    i
}

fn scan(code: &str, cfg: &Config) -> Vec<(usize, usize, Role)> {
    let mut out = Vec::new();
    let bytes = code.as_bytes();
    let mut i = 0;
    while i < code.len() {
        let rest = &code[i..];
        let c = rest.chars().next().expect("char boundary");
        if c.is_whitespace() {
            i += c.len_utf8();
            continue;
        }
        // Comments first: a quote inside a comment is not a string.
        if let Some(marker) = cfg.line_comments.iter().find(|m| rest.starts_with(**m)) {
            let end = rest.find('\n').map_or(code.len(), |j| i + j);
            out.push((i, end, Role::Comment));
            i = end;
            let _ = marker;
            continue;
        }
        if let Some((open, close)) = cfg
            .block_comments
            .iter()
            .find(|(open, _)| rest.starts_with(open))
        {
            let end = if cfg.nested_block_comments {
                // Count depth: /* outer /* inner */ still */ is
                // one comment in Rust/Kotlin/Swift.
                let mut depth = 1usize;
                let mut at = i + open.len();
                let mut end = code.len();
                while at < code.len() {
                    if code[at..].starts_with(open) {
                        depth += 1;
                        at += open.len();
                    } else if code[at..].starts_with(close) {
                        depth -= 1;
                        at += close.len();
                        if depth == 0 {
                            end = at;
                            break;
                        }
                    } else {
                        at += code[at..].chars().next().map_or(1, char::len_utf8);
                    }
                }
                end
            } else {
                rest[open.len()..]
                    .find(close)
                    .map_or(code.len(), |j| i + open.len() + j + close.len())
            };
            out.push((i, end, Role::Comment));
            i = end;
            continue;
        }
        // Preprocessor line: #include, #define, ... (C family).
        if cfg.hash == Hash::Preprocessor
            && c == '#'
            && (i == 0 || code[..i].ends_with('\n') || code[..i].trim_end().ends_with('\n'))
        {
            let end = rest.find('\n').map_or(code.len(), |j| i + j);
            // The directive word is the keyword; the rest scans
            // normally (strings keep their colour).
            let word_end = i
                + 1
                + rest[1..]
                    .bytes()
                    .take_while(|b| b.is_ascii_alphabetic())
                    .count();
            out.push((i, word_end, Role::Keyword));
            i = word_end;
            let _ = end;
            continue;
        }
        // Ruby symbol :name.
        if cfg.hash == Hash::Symbol
            && c == ':'
            && rest[1..].chars().next().is_some_and(is_ident_start)
            && !code[..i].ends_with(':')
        {
            let mut end = i + 1;
            while end < code.len() {
                let ch = code[end..].chars().next().expect("char boundary");
                if is_ident_char(ch, false) || ch == '?' || ch == '!' {
                    end += ch.len_utf8();
                } else {
                    break;
                }
            }
            out.push((i, end, Role::Function));
            i = end;
            continue;
        }
        // Raw / verbatim / prefixed strings: r#"..."#, @"...", $"...",
        // b"...", f"...", rb'...' (Rust, C#, Python prefixes).
        if is_ident_start(c)
            && let Some(end) = scan_prefixed_string(code, i)
        {
            out.push((i, end, Role::String));
            i = end;
            continue;
        }
        if cfg.lifetimes && c == '\'' {
            // A char literal ('a', '\n', '\u{1F600}') is a
            // string; anything else starting with ' is a lifetime
            // ('a, 'static, '_) and must not open a string that
            // swallows the rest of the line.
            if let Some(end) = scan_char_literal(code, i) {
                out.push((i, end, Role::String));
                i = end;
                continue;
            }
            let mut end = i + 1;
            while end < code.len() {
                let ch = code[end..].chars().next().expect("char boundary");
                if is_ident_char(ch, false) {
                    end += ch.len_utf8();
                } else {
                    break;
                }
            }
            if end > i + 1 {
                out.push((i, end, Role::Function));
                i = end;
            } else {
                i += 1;
            }
            continue;
        }
        if cfg.quotes.contains(c) {
            let end = scan_string(code, i, cfg);
            out.push((i, end, Role::String));
            i = end;
            continue;
        }
        if c.is_ascii_digit()
            || (c == '.' && rest[1..].chars().next().is_some_and(|n| n.is_ascii_digit()))
        {
            let end = scan_number(code, i);
            out.push((i, end, Role::Number));
            i = end;
            continue;
        }
        if cfg.dollar_vars && (c == '$' || c == '@') {
            let name_start = i + 1;
            if code[name_start..]
                .chars()
                .next()
                .is_some_and(|n| is_ident_start(n) || n.is_ascii_digit())
            {
                let mut end = name_start;
                while end < code.len() {
                    let ch = code[end..].chars().next().expect("char boundary");
                    if is_ident_char(ch, cfg.ident_dash) {
                        end += ch.len_utf8();
                    } else {
                        break;
                    }
                }
                out.push((i, end, Role::Function));
                i = end;
                continue;
            }
        }
        if is_ident_start(c) {
            let mut end = i;
            while end < code.len() {
                let ch = code[end..].chars().next().expect("char boundary");
                if is_ident_char(ch, cfg.ident_dash) || (ch == '.' && cfg.ident_dash) {
                    end += ch.len_utf8();
                } else {
                    break;
                }
            }
            // A trailing dot is not part of the name (wasm opcodes
            // keep theirs: local.get).
            while end > i && code[..end].ends_with('.') {
                end -= 1;
            }
            let word = &code[i..end];
            let lookup = if cfg.case_insensitive {
                word.to_lowercase()
            } else {
                word.to_string()
            };
            let role = if cfg.keywords.contains(&lookup.as_str())
                || cfg.builtins.contains(&lookup.as_str())
            {
                Some(Role::Keyword)
            } else if cfg.literals.contains(&lookup.as_str()) {
                Some(Role::Number)
            } else {
                // Function call or definition, macro, or type name.
                let after = code[end..].trim_start();
                if after.starts_with('(')
                    || after.starts_with('!') && after[1..].starts_with(['(', '[', '{'])
                    || (cfg.types && word.chars().next().is_some_and(|f| f.is_uppercase()))
                {
                    Some(Role::Function)
                } else {
                    None
                }
            };
            if let Some(role) = role {
                out.push((i, end, role));
            }
            i = end;
            continue;
        }
        i += c.len_utf8();
        let _ = bytes;
    }
    out
}

/// `r#"..."#`, `r"..."`, `@"..."`, `$"..."`, `b"..."`, `f'...'`,
/// `rb"..."` and friends, starting at `start`. `None` when the
/// identifier is not a string prefix.
fn scan_prefixed_string(code: &str, start: usize) -> Option<usize> {
    let rest = &code[start..];
    // Rust raw string.
    if let Some(after_r) = rest.strip_prefix('r') {
        let hashes = after_r.bytes().take_while(|&b| b == b'#').count();
        if after_r[hashes..].starts_with('"') {
            let close = format!("\"{}", "#".repeat(hashes));
            let body_start = start + 1 + hashes + 1;
            return Some(
                code[body_start..]
                    .find(&close)
                    .map_or(code.len(), |j| body_start + j + close.len()),
            );
        }
    }
    // One- or two-letter prefix directly against a quote.
    let prefix_len = rest
        .bytes()
        .take_while(|b| {
            matches!(
                b,
                b'b' | b'B' | b'f' | b'F' | b'r' | b'R' | b'u' | b'U' | b'@' | b'$'
            )
        })
        .count();
    if prefix_len == 0 || prefix_len > 2 {
        return None;
    }
    let quote_at = start + prefix_len;
    let quote = code[quote_at..].chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    // The prefix must not be the tail of a longer identifier.
    if code[..start]
        .chars()
        .last()
        .is_some_and(|p| is_ident_char(p, false))
    {
        return None;
    }
    let cfg = Config {
        triple_quotes: true,
        ..base()
    };
    Some(scan_string(code, quote_at, &cfg))
}

// ---------------------------------------------------------------------------
// Special languages
// ---------------------------------------------------------------------------

/// XML/HTML: tag punctuation is the keyword colour, tag and
/// attribute names the function colour, values strings, comments
/// comments. `offset` is added to every range (php-template).
#[allow(clippy::manual_strip)] // rest[4..] after the "<!--" check is the point
fn highlight_xml(code: &str, offset: usize) -> Vec<(usize, usize, Role)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < code.len() {
        let rest = &code[i..];
        if rest.starts_with("<!--") {
            let end = rest[4..].find("-->").map_or(code.len(), |j| i + 4 + j + 3);
            out.push((offset + i, offset + end, Role::Comment));
            i = end;
            continue;
        }
        if rest.starts_with('<') {
            // One tag: <name attr="value" ...> or </name> or <?...?>
            let mut j = i + 1;
            if code[j..].starts_with('/')
                || code[j..].starts_with('!')
                || code[j..].starts_with('?')
            {
                j += 1;
            }
            out.push((offset + i, offset + j, Role::Keyword));
            // Tag name.
            let name_start = j;
            while j < code.len() {
                let ch = code[j..].chars().next().expect("char boundary");
                if ch.is_alphanumeric() || matches!(ch, '-' | '_' | ':' | '.') {
                    j += ch.len_utf8();
                } else {
                    break;
                }
            }
            if j > name_start {
                out.push((offset + name_start, offset + j, Role::Function));
            }
            // Attributes until '>'.
            while j < code.len() && !code[j..].starts_with('>') {
                let ch = code[j..].chars().next().expect("char boundary");
                if ch.is_whitespace() || ch == '/' {
                    j += ch.len_utf8();
                    continue;
                }
                if ch == '"' || ch == '\'' {
                    let end = scan_string(code, j, &base());
                    out.push((offset + j, offset + end, Role::String));
                    j = end;
                    continue;
                }
                let attr_start = j;
                while j < code.len() {
                    let ch = code[j..].chars().next().expect("char boundary");
                    if ch.is_alphanumeric() || matches!(ch, '-' | '_' | ':' | '.' | '@') {
                        j += ch.len_utf8();
                    } else {
                        break;
                    }
                }
                if j > attr_start {
                    out.push((offset + attr_start, offset + j, Role::Function));
                } else {
                    j += ch.len_utf8();
                }
            }
            if j < code.len() {
                out.push((offset + j, offset + j + 1, Role::Keyword));
                j += 1;
            }
            i = j;
            continue;
        }
        i += rest.chars().next().expect("char boundary").len_utf8();
    }
    out
}

fn highlight_php_template(code: &str) -> Vec<(usize, usize, Role)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < code.len() {
        if code[i..].starts_with("<?php") || code[i..].starts_with("<?=") {
            let tag_len = if code[i..].starts_with("<?php") { 5 } else { 3 };
            out.push((i, i + tag_len, Role::Keyword));
            let body_start = i + tag_len;
            let body_end = code[body_start..]
                .find("?>")
                .map_or(code.len(), |j| body_start + j);
            for (s, e, role) in scan(&code[body_start..body_end], &config("php")) {
                out.push((body_start + s, body_start + e, role));
            }
            i = body_end;
            if code[i..].starts_with("?>") {
                out.push((i, i + 2, Role::Keyword));
                i += 2;
            }
        } else {
            let next = code[i..].find("<?").map_or(code.len(), |j| i + j);
            let end = if next == i { code.len() } else { next };
            out.extend(highlight_xml(&code[i..end], i));
            i = end;
        }
    }
    out
}

fn highlight_diff(code: &str) -> Vec<(usize, usize, Role)> {
    let mut out = Vec::new();
    let mut start = 0;
    for line in code.split_inclusive('\n') {
        let trimmed = line.trim_end_matches(['\n', '\r']);
        let role = if trimmed.starts_with("@@") {
            Some(Role::Function)
        } else if trimmed.starts_with('+') && !trimmed.starts_with("+++") {
            Some(Role::String)
        } else if trimmed.starts_with('-') && !trimmed.starts_with("---") {
            Some(Role::Keyword)
        } else if trimmed.starts_with("+++") || trimmed.starts_with("---") {
            Some(Role::Function)
        } else {
            None
        };
        if let Some(role) = role {
            out.push((start, start + trimmed.len(), role));
        }
        start += line.len();
    }
    out
}

fn highlight_markdown(code: &str) -> Vec<(usize, usize, Role)> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut in_fence = false;
    for line in code.split_inclusive('\n') {
        let trimmed = line.trim_end_matches(['\n', '\r']);
        let content = trimmed.trim_start();
        if content.starts_with("```") || content.starts_with("~~~") {
            out.push((start, start + trimmed.len(), Role::String));
            in_fence = !in_fence;
        } else if in_fence {
            out.push((start, start + trimmed.len(), Role::String));
        } else if content.starts_with('#') {
            out.push((start, start + trimmed.len(), Role::Function));
        } else if content.starts_with('>') {
            out.push((start, start + trimmed.len(), Role::Comment));
        } else {
            // Inline code and links.
            let mut i = 0;
            while i < trimmed.len() {
                let rest = &trimmed[i..];
                if rest.starts_with('`')
                    && let Some(close) = rest[1..].find('`')
                {
                    out.push((start + i, start + i + close + 2, Role::String));
                    i += close + 2;
                    continue;
                }
                if rest.starts_with('[')
                    && let Some(close) = rest.find("](")
                    && let Some(end) = rest[close..].find(')')
                {
                    out.push((start + i, start + i + close + end + 1, Role::String));
                    i += close + end + 1;
                    continue;
                }
                i += rest.chars().next().expect("char boundary").len_utf8();
            }
        }
        start += line.len();
    }
    out
}

fn highlight_css(code: &str, lang: &str) -> Vec<(usize, usize, Role)> {
    let cfg = Config {
        line_comments: if lang == "css" { &[] } else { &["//"] },
        quotes: "\"'",
        keywords: &[
            "important",
            "media",
            "supports",
            "keyframes",
            "font-face",
            "import",
            "charset",
            "namespace",
            "page",
            "layer",
            "container",
            "property",
            "mixin",
            "include",
            "function",
            "return",
            "if",
            "else",
            "for",
            "each",
            "while",
            "extend",
            "use",
            "forward",
            "debug",
            "warn",
            "error",
            "content",
            "at-root",
        ],
        types: false,
        dollar_vars: true,
        ident_dash: true,
        ..base()
    };
    let mut out = scan(code, &cfg);
    // Property names (identifier before ':') and at-rules.
    let mut i = 0;
    while i < code.len() {
        let rest = &code[i..];
        let c = rest.chars().next().expect("char boundary");
        if c == '@' || c == '#' || c == '.' {
            let mut end = i + 1;
            while end < code.len() {
                let ch = code[end..].chars().next().expect("char boundary");
                if is_ident_char(ch, true) {
                    end += ch.len_utf8();
                } else {
                    break;
                }
            }
            if end > i + 1 {
                out.push((
                    i,
                    end,
                    if c == '@' {
                        Role::Keyword
                    } else {
                        Role::Function
                    },
                ));
            }
            i = end.max(i + 1);
            continue;
        }
        if is_ident_start(c) {
            let mut end = i;
            while end < code.len() {
                let ch = code[end..].chars().next().expect("char boundary");
                if is_ident_char(ch, true) {
                    end += ch.len_utf8();
                } else {
                    break;
                }
            }
            if code[end..].trim_start().starts_with(':')
                && !code[end..].trim_start().starts_with("::")
            {
                out.push((i, end, Role::Function));
            }
            i = end;
            continue;
        }
        i += c.len_utf8();
    }
    out
}

fn highlight_json(code: &str) -> Vec<(usize, usize, Role)> {
    let cfg = Config {
        line_comments: &["//"],
        quotes: "\"'",
        keywords: &[],
        literals: &["true", "false", "null"],
        types: false,
        ..base()
    };
    let mut out = Vec::new();
    for (s, e, role) in scan(code, &cfg) {
        // A string followed by ':' is a key: the function colour.
        let role = if role == Role::String && code[e..].trim_start().starts_with(':') {
            Role::Function
        } else {
            role
        };
        out.push((s, e, role));
    }
    out
}

fn highlight_ini(code: &str) -> Vec<(usize, usize, Role)> {
    let mut out = Vec::new();
    let mut start = 0;
    for line in code.split_inclusive('\n') {
        let trimmed = line.trim_end_matches(['\n', '\r']);
        let content = trimmed.trim_start();
        let indent = trimmed.len() - content.len();
        if content.starts_with(';') || content.starts_with('#') {
            out.push((start, start + trimmed.len(), Role::Comment));
        } else if content.starts_with('[') {
            let end = content.find(']').map_or(trimmed.len(), |j| indent + j + 1);
            out.push((start + indent, start + end, Role::Function));
        } else if let Some(eq) = content.find('=') {
            let key = content[..eq].trim_end();
            if !key.is_empty() {
                out.push((start + indent, start + indent + key.len(), Role::Function));
            }
            let value_start = indent + eq + 1;
            for (s, e, role) in scan(
                &trimmed[value_start..],
                &Config {
                    line_comments: &[],
                    block_comments: &[],
                    quotes: "\"'",
                    types: false,
                    ..base()
                },
            ) {
                out.push((start + value_start + s, start + value_start + e, role));
            }
        }
        start += line.len();
    }
    out
}

fn highlight_yaml(code: &str) -> Vec<(usize, usize, Role)> {
    let mut out = Vec::new();
    let mut start = 0;
    for line in code.split_inclusive('\n') {
        let trimmed = line.trim_end_matches(['\n', '\r']);
        // Comment: # at line start or after whitespace.
        let comment_at = trimmed.char_indices().find_map(|(i, c)| {
            if c == '#' && (i == 0 || trimmed[..i].ends_with(char::is_whitespace)) {
                Some(i)
            } else {
                None
            }
        });
        let body = &trimmed[..comment_at.unwrap_or(trimmed.len())];
        // Key before the first ': ' or trailing ':'.
        let content = body.trim_start_matches([' ', '\t', '-']);
        let indent = body.len() - content.len();
        if let Some(colon) = content.find(':') {
            let key = content[..colon].trim_end();
            let after = &content[colon + 1..];
            if !key.is_empty()
                && !key.contains(['"', '\'', '[', ']', '{', '}'])
                && (after.is_empty() || after.starts_with(char::is_whitespace))
            {
                out.push((start + indent, start + indent + key.len(), Role::Function));
            }
        }
        for (s, e, role) in scan(
            body,
            &Config {
                line_comments: &[],
                block_comments: &[],
                quotes: "\"'",
                keywords: &[],
                literals: &["true", "false", "null", "~", "yes", "no", "on", "off"],
                types: false,
                ..base()
            },
        ) {
            // Skip the key range already emitted.
            if out
                .last()
                .is_some_and(|&(ls, le, _)| start + s >= ls && start + e <= le)
            {
                continue;
            }
            out.push((start + s, start + e, role));
        }
        if let Some(at) = comment_at {
            out.push((start + at, start + trimmed.len(), Role::Comment));
        }
        start += line.len();
    }
    out
}

fn highlight_makefile(code: &str) -> Vec<(usize, usize, Role)> {
    let mut out = Vec::new();
    let mut start = 0;
    for line in code.split_inclusive('\n') {
        let trimmed = line.trim_end_matches(['\n', '\r']);
        if trimmed.trim_start().starts_with('#') {
            out.push((start, start + trimmed.len(), Role::Comment));
        } else {
            // Target or variable before ':' / '='.
            if !trimmed.starts_with('\t') {
                if let Some(colon) = trimmed.find(':') {
                    let target = trimmed[..colon].trim_end();
                    if !target.is_empty() && !target.contains('=') {
                        out.push((start, start + target.len(), Role::Function));
                    }
                } else if let Some(eq) = trimmed.find('=') {
                    let var = trimmed[..eq].trim_end().trim_end_matches(['?', ':', '+']);
                    if !var.is_empty() {
                        out.push((start, start + var.len(), Role::Function));
                    }
                }
            }
            // $(VAR) references and strings.
            let mut i = 0;
            while i < trimmed.len() {
                if trimmed[i..].starts_with("$(") || trimmed[i..].starts_with("${") {
                    let close = if trimmed[i..].starts_with("$(") {
                        ')'
                    } else {
                        '}'
                    };
                    let end = trimmed[i..]
                        .find(close)
                        .map_or(trimmed.len(), |j| i + j + 1);
                    out.push((start + i, start + end, Role::Function));
                    i = end;
                    continue;
                }
                i += trimmed[i..]
                    .chars()
                    .next()
                    .expect("char boundary")
                    .len_utf8();
            }
        }
        start += line.len();
    }
    out
}

fn highlight_shell(code: &str) -> Vec<(usize, usize, Role)> {
    // Prompt lines: "$ command" / "> command"; the command is bash.
    let mut out = Vec::new();
    let mut start = 0;
    for line in code.split_inclusive('\n') {
        let trimmed = line.trim_end_matches(['\n', '\r']);
        let command_at = if trimmed.starts_with("$ ") || trimmed.starts_with("> ") {
            2
        } else {
            0
        };
        for (s, e, role) in scan(&trimmed[command_at..], &config("bash")) {
            out.push((start + command_at + s, start + command_at + e, role));
        }
        start += line.len();
    }
    out
}

fn highlight_python_repl(code: &str) -> Vec<(usize, usize, Role)> {
    let mut out = Vec::new();
    let mut start = 0;
    for line in code.split_inclusive('\n') {
        let trimmed = line.trim_end_matches(['\n', '\r']);
        let code_at = if trimmed.starts_with(">>> ") || trimmed.starts_with("... ") {
            4
        } else if trimmed == ">>>" || trimmed == "..." {
            trimmed.len()
        } else {
            // Output lines stay plain.
            start += line.len();
            continue;
        };
        for (s, e, role) in scan(&trimmed[code_at..], &config("python")) {
            out.push((start + code_at + s, start + code_at + e, role));
        }
        start += line.len();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roles<'a>(code: &'a str, lang: &str) -> Vec<(&'a str, Role)> {
        highlight(code, lang)
            .iter()
            .map(|(s, e, r)| (&code[*s..*e], *r))
            .collect()
    }

    #[test]
    fn extra_javascript_keywords_strings_numbers_and_calls() {
        let got = roles("const x = 1; // note\nfoo(\"bar\")", "js");
        assert!(got.contains(&("const", Role::Keyword)));
        assert!(got.contains(&("1", Role::Number)));
        assert!(got.contains(&("// note", Role::Comment)));
        assert!(got.contains(&("foo", Role::Function)));
        assert!(got.contains(&("\"bar\"", Role::String)));
    }

    #[test]
    fn extra_unknown_language_and_plaintext_are_plain() {
        assert!(highlight("const x = 1", "powershell").is_empty());
        assert!(highlight("const x = 1", "plaintext").is_empty());
        assert!(highlight("const x = 1", "").is_empty());
        assert_eq!(canonical_language("JS"), Some("javascript"));
        assert_eq!(canonical_language("c++"), Some("cpp"));
        assert_eq!(canonical_language("toml"), Some("ini"));
        assert_eq!(canonical_language("js title=\"x\""), Some("javascript"));
    }

    #[test]
    fn extra_rust_raw_strings_macros_and_types() {
        let code =
            "fn main() { let s = r#\"raw\"#; println!(\"{}\", s); let v: Vec<u8> = vec![]; }";
        let got = roles(code, "rs");
        assert!(got.contains(&("fn", Role::Keyword)));
        assert!(got.contains(&("main", Role::Function)));
        assert!(got.contains(&("r#\"raw\"#", Role::String)));
        assert!(got.contains(&("println", Role::Function)));
        assert!(got.contains(&("Vec", Role::Function)));
    }

    #[test]
    fn extra_python_and_sql_and_xml() {
        let got = roles("def f(x):\n    return 'a'  # hi", "python");
        assert!(got.contains(&("def", Role::Keyword)));
        assert!(got.contains(&("f", Role::Function)));
        assert!(got.contains(&("'a'", Role::String)));
        assert!(got.contains(&("# hi", Role::Comment)));

        let got = roles("SELECT name FROM t WHERE id = 3 -- all", "sql");
        assert!(got.contains(&("SELECT", Role::Keyword)));
        assert!(got.contains(&("3", Role::Number)));
        assert!(got.contains(&("-- all", Role::Comment)));

        let got = roles("<p class=\"x\">hi</p><!-- c -->", "html");
        assert!(got.contains(&("p", Role::Function)));
        assert!(got.contains(&("class", Role::Function)));
        assert!(got.contains(&("\"x\"", Role::String)));
        assert!(got.contains(&("<!-- c -->", Role::Comment)));
    }

    #[test]
    fn extra_ranges_are_sorted_and_do_not_overlap() {
        for lang in [
            "rust",
            "python",
            "javascript",
            "css",
            "yaml",
            "xml",
            "bash",
            "sql",
            "markdown",
            "diff",
            "json",
            "ini",
            "makefile",
            "php-template",
            "wasm",
            "graphql",
        ] {
            let code = "const x = \"a\"; // c\n# head\nkey: value\n<div a=\"1\">t</div>\n+added\n";
            let ranges = highlight(code, lang);
            for pair in ranges.windows(2) {
                assert!(pair[0].1 <= pair[1].0, "{lang}: {ranges:?}");
            }
        }
    }

    #[test]
    fn extra_every_registered_language_resolves() {
        assert_eq!(LANGUAGES.len(), 36);
        for (name, aliases) in LANGUAGES {
            assert_eq!(canonical_language(name), Some(*name));
            for alias in *aliases {
                assert_eq!(canonical_language(alias), Some(*name), "{alias}");
            }
            // Highlighting something never panics.
            let _ = highlight("x = 1 // c\n\"s\" 't' # h\n<tag a=\"b\">", name);
        }
    }
}

#[cfg(test)]
mod lane_b_tests {
    use super::*;

    fn roles<'a>(code: &'a str, lang: &str) -> Vec<(&'a str, Role)> {
        highlight(code, lang)
            .iter()
            .map(|(s, e, r)| (&code[*s..*e], *r))
            .collect()
    }

    #[test]
    fn rust_lifetimes_are_not_strings() {
        let code = "fn f<'a>(x: &'a str) -> &'a str { let s = \"hi\"; x }";
        let got = roles(code, "rust");
        assert!(got.contains(&("'a", Role::Function)), "{got:?}");
        assert!(got.contains(&("\"hi\"", Role::String)), "{got:?}");
        assert!(
            got.iter()
                .filter(|(_, r)| *r == Role::String)
                .all(|(t, _)| *t == "\"hi\""),
            "{got:?}"
        );
        // Char literals still read as strings.
        let code = r"let a = 'x'; let b = '\n'; let c = '\''; let d: &'static str = s;";
        let got = roles(code, "rust");
        assert!(got.contains(&("'x'", Role::String)), "{got:?}");
        assert!(got.contains(&(r"'\n'", Role::String)), "{got:?}");
        assert!(got.contains(&("'static", Role::Function)), "{got:?}");
    }

    #[test]
    fn nested_block_comments_end_at_the_outer_close() {
        for lang in ["rust", "kotlin", "swift"] {
            let code = "/* outer /* inner */ still comment */ let x = 1;";
            let got = roles(code, lang);
            assert!(
                got.contains(&("/* outer /* inner */ still comment */", Role::Comment)),
                "{lang}: {got:?}"
            );
        }
        // C does not nest: the comment ends at the first close.
        let code = "/* outer /* inner */ int x;";
        let got = roles(code, "c");
        assert!(
            got.contains(&("/* outer /* inner */", Role::Comment)),
            "{got:?}"
        );
    }
}
