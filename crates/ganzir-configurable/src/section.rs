//! A declared section: [`SectionSchema`] and the
//! [`config_section!`](crate::config_section) macro that implements it.

/// Defines how a named table loads as typed restart-only and live values.
///
/// Each top-level key has exactly one owner: a restart-only key belongs to
/// [`Configurable::Config`](crate::Configurable::Config), a live key to
/// [`LiveConfigurable::Live`](crate::LiveConfigurable::Live). A loader reads
/// the whole section once, through [`deserialize_section`](Self::deserialize_section),
/// so nothing probes either half to decide which keys are live or unknown.
///
/// Implement it with the macro. An implementation by hand must keep the
/// same contract, and `ganzir-config`'s typed loader still refuses one
/// whose [`KEYS`](Self::KEYS) names a key twice.
///
/// Both halves require [`Eq`] so the loader can compare decoded values.
///
/// # Examples
///
/// A restart-only field must implement [`Eq`], even for a hand-written schema.
///
/// ```compile_fail
/// # use ganzir_configurable::{Configurable, LiveConfigurable, SectionSchema};
/// #[derive(Debug, Clone, PartialEq, serde::Deserialize)]
/// pub struct Restart { ratio: f64 }
/// #[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
/// pub struct Live {}
/// pub struct P;
/// impl Configurable for P { type Config = Restart; }
/// impl LiveConfigurable for P { type Live = Live; }
/// impl SectionSchema for P {
///     const KEYS: &'static [&'static str] = &["ratio"];
///     fn deserialize_section<'de, D: serde::Deserializer<'de>>(
///         input: D,
///     ) -> Result<(Restart, Live), D::Error> {
///         serde::Deserialize::deserialize(input).map(|r| (r, Live {}))
///     }
///     fn restart_changes(_: &Restart, _: &Restart, _: impl FnMut(&'static str)) {}
/// }
/// ```
///
/// Use an equality-comparable type such as [`u64`] for the field.
///
/// ```
/// # use ganzir_configurable::{Configurable, LiveConfigurable, SectionSchema};
/// #[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
/// pub struct Restart { ratio: u64 }
/// #[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
/// pub struct Live {}
/// pub struct P;
/// impl Configurable for P { type Config = Restart; }
/// impl LiveConfigurable for P { type Live = Live; }
/// impl SectionSchema for P {
///     const KEYS: &'static [&'static str] = &["ratio"];
///     fn deserialize_section<'de, D: serde::Deserializer<'de>>(
///         input: D,
///     ) -> Result<(Restart, Live), D::Error> {
///         serde::Deserialize::deserialize(input).map(|r| (r, Live {}))
///     }
///     fn restart_changes(_: &Restart, _: &Restart, _: impl FnMut(&'static str)) {}
/// }
/// ```
// design-basis:ganzir-config/config-file
pub trait SectionSchema: crate::LiveConfigurable + crate::Configurable<Config: Eq> {
    /// The TOML name of every top-level key, restart-only keys first, each
    /// in declaration order.
    const KEYS: &'static [&'static str];

    /// Reads the whole section once into its two halves, with defaults
    /// applied.
    ///
    /// A key the section doesn't declare is skipped as
    /// [`IgnoredAny`](serde::de::IgnoredAny), so a loader that watches for
    /// ignored keys reports it as unknown.
    ///
    /// # Errors
    ///
    /// The deserializer's error for a value a field rejects, a required
    /// field left out, or a section that isn't a table.
    ///
    /// # Panics
    ///
    /// Propagates panics from field defaults or deserializers.
    fn deserialize_section<'de, D: serde::Deserializer<'de>>(
        input: D,
    ) -> Result<(Self::Config, Self::Live), D::Error>;

    /// Calls `changed` with the TOML name of each restart-only key whose
    /// value differs between `old` and `new`, in declaration order.
    ///
    /// The comparison is the field type's own `Eq`, so two spellings of one
    /// value, such as `"60 seconds"` and `"1 minute"` for a
    /// [`TimeLimit`](crate::TimeLimit), compare equal.
    ///
    /// # Panics
    ///
    /// Propagates a panic from `changed` or from a field's equality comparison.
    fn restart_changes(old: &Self::Config, new: &Self::Config, changed: impl FnMut(&'static str));
}

/// Whether no two of `keys` are the same string.
///
/// For [`config_section!`](crate::config_section)'s compile-time check that
/// each TOML name has one owner.
#[doc(hidden)]
pub const fn distinct(keys: &[&str]) -> bool {
    let mut rest = keys;
    while let [first, tail @ ..] = rest {
        let mut others = tail;
        while let [other, more @ ..] = others {
            if same(first.as_bytes(), other.as_bytes()) {
                return false;
            }
            others = more;
        }
        rest = tail;
    }
    true
}

/// Whether `a` and `b` hold the same bytes, usable in a `const`.
const fn same(mut a: &[u8], mut b: &[u8]) -> bool {
    loop {
        match (a, b) {
            ([], []) => return true,
            ([x, a_rest @ ..], [y, b_rest @ ..]) if *x == *y => {
                a = a_rest;
                b = b_rest;
            }
            _ => return false,
        }
    }
}

/// Declares a plugin's TOML keys, types, reload policy and defaults.
///
/// From that one list it generates the plugin's
/// [`Configurable::Config`](crate::Configurable::Config) (the `restart`
/// struct) and [`LiveConfigurable::Live`](crate::LiveConfigurable::Live)
/// (the `live` struct), under the names you give them, and implements
/// [`Configurable`](crate::Configurable),
/// [`LiveConfigurable`](crate::LiveConfigurable) and [`SectionSchema`] for
/// the plugin, so the typed loader reads the section whole.
///
/// # Examples
///
/// ```
/// use ganzir_configurable::{config_section, TimeLimit};
///
/// pub struct Client;
///
/// config_section! {
///     plugin Client;
///
///     /// The client's settings read once, at startup.
///     #[derive(Copy)]
///     restart pub struct ClientConfig {
///         /// How many runs to ask for. Required: no number of runs is a
///         /// sensible default.
///         pub runs: u32 => "runs",
///         /// How many steps each run takes. Defaults to 1.
///         pub steps: u32 => "steps" default = one_step,
///     }
///
///     /// The client's live values.
///     live pub struct ClientLive {
///         /// How long to wait for a run. Defaults to a minute.
///         pub wait: TimeLimit => "wait" default = one_minute,
///     }
/// }
///
/// fn one_step() -> u32 {
///     1
/// }
/// fn one_minute() -> TimeLimit {
///     TimeLimit::After(60_000)
/// }
/// ```
///
/// # Rules
///
/// - **Each key has exactly one owner.** A TOML name declared twice, in one
///   struct or across both, doesn't compile.
/// - **Live or restart-only is per top-level key**, as declared, and is
///   never probed from serde: a change anywhere under a live key is live.
///   Declare a [`SecretRef`](crate::SecretRef) or a
///   [`Derived<T>`](crate::Derived) restart-only. Nothing inspects field
///   types to enforce that: a `live` struct holding a `SecretRef` compiles,
///   and is a mistake.
/// - **Named tables only.** The section is a table of named keys. There is
///   no `#[serde(flatten)]` and no section whose root is an array: a field
///   takes doc comments and no other attribute, and the generated structs
///   don't derive serde's `Deserialize`, so no `#[serde(…)]` attribute
///   applies. A list of instances is a field, `items = [ … ]`.
/// - **Every field type is `Eq`.** Both structs derive `PartialEq` and `Eq`
///   (and `Debug` and `Clone`), so an `f64` field doesn't compile. Arrays,
///   and types with their own `Deserialize`, are fine.
/// - **Defaults.** A key left out of the file takes its `default = path`,
///   a function called with no arguments. Otherwise, if the struct is
///   declared `: Default`, it takes that field of the struct's own
///   [`Default`] impl, which you write. Otherwise the key is required, and
///   leaving it out is serde's "missing field" error.
/// - **Attributes.** Attributes on a struct, such as `#[derive(Copy)]` or
///   a doc comment, are kept. Doc comments on fields are kept.
///
/// The `restart` struct comes first and the `live` struct second; either
/// may have no fields. Omit the `live` struct to use [`NoLive`](crate::NoLive)
/// for a section with no live keys.
///
/// # A struct-level default
///
/// The `LogConfig` style: every key defaults to the struct's own
/// [`Default`].
///
/// ```
/// use ganzir_configurable::config_section;
///
/// pub struct Log;
///
/// config_section! {
///     plugin Log;
///
///     /// Read once, at startup.
///     restart pub struct LogConfig: Default {
///         /// Append to this file when present.
///         pub file: Option<String> => "file",
///     }
///
///     /// Live.
///     live pub struct LogLive: Default {
///         /// The minimum level printed.
///         pub level: String => "level",
///     }
/// }
///
/// impl Default for LogConfig {
///     fn default() -> Self {
///         Self { file: None }
///     }
/// }
/// impl Default for LogLive {
///     fn default() -> Self {
///         Self { level: "info".into() }
///     }
/// }
/// ```
///
/// # Refused at compile time
///
/// A flattened field fails to compile.
///
/// ```compile_fail
/// # use ganzir_configurable::config_section;
/// # #[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
/// # pub struct Inner { pub b: u32 }
/// pub struct P;
/// config_section! {
///     plugin P;
///     /// Startup.
///     restart pub struct PConfig {
///         /// The inner table.
///         #[serde(flatten)]
///         pub inner: Inner => "inner",
///     }
///     /// Live.
///     live pub struct PLive {}
/// }
/// ```
///
/// Declare a named key for the nested table.
///
/// ```
/// # use ganzir_configurable::config_section;
/// # #[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
/// # pub struct Inner { pub b: u32 }
/// pub struct P;
/// config_section! {
///     plugin P;
///     /// Startup.
///     restart pub struct PConfig {
///         /// The inner table.
///         pub inner: Inner => "inner",
///     }
///     /// Live.
///     live pub struct PLive {}
/// }
/// ```
///
/// An `f64` field doesn't compile, since it isn't `Eq`:
///
/// ```compile_fail
/// # use ganzir_configurable::config_section;
/// pub struct P;
/// config_section! {
///     plugin P;
///     /// Startup.
///     restart pub struct PConfig {}
///     /// Live.
///     live pub struct PLive {
///         /// A ratio.
///         pub ratio: f64 => "ratio",
///     }
/// }
/// ```
///
/// Use a field type with equality, such as [`u64`].
///
/// ```
/// # use ganzir_configurable::config_section;
/// pub struct P;
/// config_section! {
///     plugin P;
///     /// Startup.
///     restart pub struct PConfig {}
///     /// Live.
///     live pub struct PLive {
///         /// A ratio.
///         pub ratio: u64 => "ratio",
///     }
/// }
/// ```
///
/// A TOML name declared twice, here once in each struct, doesn't compile:
///
/// ```compile_fail
/// # use ganzir_configurable::config_section;
/// pub struct P;
/// config_section! {
///     plugin P;
///     /// Startup.
///     restart pub struct PConfig {
///         /// Read at startup.
///         pub at_start: u32 => "level",
///     }
///     /// Live.
///     live pub struct PLive {
///         /// Read live.
///         pub live: u32 => "level",
///     }
/// }
/// ```
///
/// Give each field its own name.
///
/// ```
/// # use ganzir_configurable::config_section;
/// pub struct P;
/// config_section! {
///     plugin P;
///     /// Startup.
///     restart pub struct PConfig {
///         /// Read at startup.
///         pub at_start: u32 => "start-level",
///     }
///     /// Live.
///     live pub struct PLive {
///         /// Read live.
///         pub live: u32 => "level",
///     }
/// }
/// ```
/// A restart-only declaration also rejects a repeated TOML name.
///
/// ```compile_fail
/// use ganzir_configurable::config_section;
/// struct P;
/// config_section! {
///     plugin P;
///     restart struct Config {
///         first: u32 => "level",
///         second: u32 => "level",
///     }
/// }
/// ```
///
/// ```
/// use ganzir_configurable::config_section;
/// struct P;
/// config_section! {
///     plugin P;
///     restart struct Config {
///         first: u32 => "level",
///         second: u32 => "other",
///     }
/// }
/// ```
#[macro_export]
macro_rules! config_section {
    (@live_type $live:ident) => { $live };
    (@live_type) => { $crate::NoLive };
    (@live_value $live:ident { $($fields:tt)* }) => { $live { $($fields)* } };
    (@live_value) => { $crate::NoLive {} };
    (
        @declared plugin $plugin:ty;
        config_default $config_default:tt;

        $(#[$config_attr:meta])*
        restart $config_vis:vis struct $config:ident {
            $(
                $(#[doc = $s_doc:expr])*
                $s_vis:vis $s:ident : $s_ty:ty => $s_key:literal $(default = $s_default:path)?
            ),*
        }

        $(
            $(#[$live_attr:meta])*
            live_default $live_default:tt;
            live $live_vis:vis struct $live:ident {
                $(
                    $(#[doc = $l_doc:expr])*
                    $l_vis:vis $l:ident : $l_ty:ty => $l_key:literal $(default = $l_default:path)?
                ),*
            }
        )?
    ) => {
        $(#[$config_attr])*
        #[derive(Debug, Clone, PartialEq, Eq)]
        $config_vis struct $config {
            $(
                $(#[doc = $s_doc])*
                $s_vis $s: $s_ty,
            )*
        }

        $(
            $(#[$live_attr])*
            #[derive(Debug, Clone, PartialEq, Eq)]
            $live_vis struct $live {
                $(
                    $(#[doc = $l_doc])*
                    $l_vis $l: $l_ty,
                )*
            }
        )?

        impl $crate::Configurable for $plugin {
            type Config = $config;
        }

        impl $crate::LiveConfigurable for $plugin {
            type Live = $crate::config_section!(@live_type $($live)?);
        }

        const _: () = {
            use $crate::__private::serde;

            ::core::assert!(
                $crate::__private::distinct(&[$($s_key,)* $($($l_key,)*)?]),
                "config_section!: a TOML name is declared twice; each key has one owner",
            );

            /// Each restart-only key's value as read, in a namespace of its
            /// own, so a live field with the same Rust name can't take it.
            #[allow(non_snake_case, reason = "the caller's field names")]
            struct __ConfigSectionRestart {
                $($s: ::core::option::Option<$s_ty>,)*
            }

            /// Each live key's value as read.
            #[allow(non_snake_case, reason = "the caller's field names")]
            struct __ConfigSectionLive {
                $($($l: ::core::option::Option<$l_ty>,)*)?
            }

            /// Reads one table of the section: the restart-only keys, the
            /// live keys, or both. A key it doesn't read is skipped as
            /// `IgnoredAny`.
            struct __ConfigSectionVisitor {
                restart: bool,
                live: bool,
            }

            impl<'de> serde::de::Visitor<'de> for __ConfigSectionVisitor {
                type Value = (
                    ::core::option::Option<$config>,
                    ::core::option::Option<$crate::config_section!(@live_type $($live)?)>,
                );

                fn expecting(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                    f.write_str("a table of named settings")
                }

                #[allow(unused_mut, reason = "a struct may have no fields")]
                fn visit_map<A: serde::de::MapAccess<'de>>(
                    self,
                    mut map: A,
                ) -> ::core::result::Result<Self::Value, A::Error> {
                    let mut restart_slots = __ConfigSectionRestart {
                        $($s: ::core::option::Option::None,)*
                    };
                    let mut _live_slots = __ConfigSectionLive {
                        $($($l: ::core::option::Option::None,)*)?
                    };
                    while let ::core::option::Option::Some(key) =
                        map.next_key::<$crate::__private::String>()?
                    {
                        match key.as_str() {
                            $($s_key if self.restart => {
                                restart_slots.$s = ::core::option::Option::Some(map.next_value()?);
                            })*
                            $($($l_key if self.live => {
                                _live_slots.$l = ::core::option::Option::Some(map.next_value()?);
                            })*)?
                            _ => {
                                map.next_value::<serde::de::IgnoredAny>()?;
                            }
                        }
                    }
                    let config = if self.restart {
                        ::core::option::Option::Some($config {
                            $($s: $crate::__config_section_or!(
                                restart_slots.$s, $s, $s_key, [$($s_default)?], $config_default
                            ),)*
                        })
                    } else {
                        ::core::option::Option::None
                    };
                    let live = if self.live {
                        ::core::option::Option::Some($crate::config_section! {
                            @live_value $(
                                $live {
                                    $($l: $crate::__config_section_or!(
                                        _live_slots.$l, $l, $l_key, [$($l_default)?], $live_default
                                    ),)*
                                }
                            )?
                        })
                    } else {
                        ::core::option::Option::None
                    };
                    ::core::result::Result::Ok((config, live))
                }
            }

            /// The error for a half the visitor was asked for but didn't
            /// give, which it always gives.
            fn __config_section_missing<E: serde::de::Error>() -> E {
                E::custom("config_section!: a requested half was not read")
            }

            impl<'de> serde::Deserialize<'de> for $config {
                fn deserialize<D: serde::Deserializer<'de>>(
                    input: D,
                ) -> ::core::result::Result<Self, D::Error> {
                    let (config, _) = input.deserialize_map(__ConfigSectionVisitor {
                        restart: true,
                        live: false,
                    })?;
                    config.ok_or_else(__config_section_missing)
                }
            }

            $(
                impl<'de> serde::Deserialize<'de> for $live {
                    fn deserialize<D: serde::Deserializer<'de>>(
                        input: D,
                    ) -> ::core::result::Result<Self, D::Error> {
                        let (_, live) = input.deserialize_map(__ConfigSectionVisitor {
                            restart: false,
                            live: true,
                        })?;
                        live.ok_or_else(__config_section_missing)
                    }
                }
            )?

            impl $crate::SectionSchema for $plugin {
                const KEYS: &'static [&'static str] = &[$($s_key,)* $($($l_key,)*)?];

                fn deserialize_section<'de, D: serde::Deserializer<'de>>(
                    input: D,
                ) -> ::core::result::Result<
                    ($config, $crate::config_section!(@live_type $($live)?)),
                    D::Error,
                > {
                    match input.deserialize_map(__ConfigSectionVisitor {
                        restart: true,
                        live: true,
                    })? {
                        (::core::option::Option::Some(config), ::core::option::Option::Some(live)) => {
                            ::core::result::Result::Ok((config, live))
                        }
                        _ => ::core::result::Result::Err(__config_section_missing()),
                    }
                }

                #[allow(unused_variables, unused_mut, reason = "a section may have no restart-only keys")]
                fn restart_changes(
                    old: &$config,
                    new: &$config,
                    mut changed: impl FnMut(&'static str),
                ) {
                    $(if old.$s != new.$s {
                        changed($s_key);
                    })*
                }
            }
        };
    };
    (
        plugin $plugin:ty;

        $(#[$config_attr:meta])*
        restart $config_vis:vis struct $config:ident $(: $config_default:ident)? {
            $(
                $(#[doc = $s_doc:expr])*
                $s_vis:vis $s:ident : $s_ty:ty => $s_key:literal $(default = $s_default:path)?
            ),* $(,)?
        }

        $(
            $(#[$live_attr:meta])*
            live $live_vis:vis struct $live:ident $(: $live_default:ident)? {
                $(
                    $(#[doc = $l_doc:expr])*
                    $l_vis:vis $l:ident : $l_ty:ty => $l_key:literal $(default = $l_default:path)?
                ),* $(,)?
            }
        )?
    ) => {
        $crate::config_section! {
            @declared plugin $plugin;
            config_default [$($config $config_default)?];

            $(#[$config_attr])*
            restart $config_vis struct $config {
                $(
                    $(#[doc = $s_doc])*
                    $s_vis $s : $s_ty => $s_key $(default = $s_default)?
                ),*
            }

            $(
                $(#[$live_attr])*
                live_default [$($live $live_default)?];
                live $live_vis struct $live {
                    $(
                        $(#[doc = $l_doc])*
                        $l_vis $l : $l_ty => $l_key $(default = $l_default)?
                    ),*
                }
            )?
        }
    };
}

/// A declared field's value: the one read, or else its default, or else
/// serde's "missing field" error.
#[doc(hidden)]
#[macro_export]
macro_rules! __config_section_or {
    ($slot:expr, $field:ident, $key:literal, [$default:path], [$($struct_default:tt)*]) => {
        match $slot {
            ::core::option::Option::Some(value) => value,
            ::core::option::Option::None => $default(),
        }
    };
    ($slot:expr, $field:ident, $key:literal, [], [$struct:ident Default]) => {
        match $slot {
            ::core::option::Option::Some(value) => value,
            ::core::option::Option::None => <$struct as ::core::default::Default>::default().$field,
        }
    };
    ($slot:expr, $field:ident, $key:literal, [], [$struct:ident $other:ident]) => {
        ::core::compile_error!(::core::concat!(
            "config_section!: write `",
            ::core::stringify!($struct),
            ": Default` for a struct whose keys default to its own `Default`, not `: ",
            ::core::stringify!($other),
            "`",
        ))
    };
    ($slot:expr, $field:ident, $key:literal, [], []) => {
        match $slot {
            ::core::option::Option::Some(value) => value,
            ::core::option::Option::None => {
                return ::core::result::Result::Err(
                    $crate::__private::serde::de::Error::missing_field($key),
                );
            }
        }
    };
}
