//! `#[uf_cmd::command]` (0.3.0, Server-Edition): Ein Befehl wird einmal geschrieben (wie bisher mit `#[tauri::command]`)
//! und ist aus beiden Huellen gleich aufrufbar – Tauri und `unforget-server` (HTTP). Das Makro laesst die Funktion
//! unveraendert und erzeugt daneben `pub struct <name> {}` mit `call(app, args)`: Argumente als JSON-Objekt mit
//! camelCase-Namen (wie Tauri), Ergebnis als JSON. Parameter `AppHandle` bekommen die App, `State<…>` ihren Zustand.
use proc_macro::TokenStream;
use quote::{format_ident, quote};
use syn::{parse_macro_input, FnArg, ItemFn, Pat, ReturnType, Type};

fn camel(s: &str) -> String {
    let mut out = String::new();
    let mut up = false;
    for c in s.trim_start_matches('_').chars() {
        if c == '_' {
            up = true;
        } else if up {
            out.extend(c.to_uppercase());
            up = false;
        } else {
            out.push(c);
        }
    }
    out
}

fn last_ident(t: &Type) -> Option<String> {
    match t {
        Type::Path(p) => p.path.segments.last().map(|s| s.ident.to_string()),
        Type::Reference(r) => last_ident(&r.elem),
        _ => None,
    }
}

#[proc_macro_attribute]
pub fn command(_attr: TokenStream, item: TokenStream) -> TokenStream {
    let f = parse_macro_input!(item as ItemFn);
    let name = &f.sig.ident;
    let vis = &f.vis;
    let is_async = f.sig.asyncness.is_some();
    let mut fields = vec![];
    let mut call_args = vec![];
    for (i, a) in f.sig.inputs.iter().enumerate() {
        let FnArg::Typed(pt) = a else { continue };
        let ty = &*pt.ty;
        let pname = match &*pt.pat {
            Pat::Ident(id) => id.ident.clone(),
            _ => format_ident!("__a{}", i),
        };
        match last_ident(ty).as_deref() {
            Some("AppHandle") => call_args.push(quote! { __app.clone() }),
            Some("State") => call_args.push(quote! { __app.state() }),
            _ => {
                let key = camel(&pname.to_string());
                // Typ ohne Lebensdauer-Parameter (Argumente sind immer besessene Werte)
                fields.push(quote! { #[serde(rename = #key)] #pname: #ty });
                call_args.push(quote! { __a.#pname });
            }
        }
    }
    // Rueckgabe: R<T>/Result<T, E> -> Ok/Err, sonst ein Wert (oder nichts)
    let is_result = match &f.sig.output {
        ReturnType::Type(_, t) => matches!(last_ident(t).as_deref(), Some("R" | "Result")),
        ReturnType::Default => false,
    };
    let invoke = if is_async { quote! { #name(#(#call_args),*).await } } else { quote! { #name(#(#call_args),*) } };
    let wrap = if is_result {
        quote! { match __r { Ok(v) => ::serde_json::to_value(v).map_err(|e| e.to_string()), Err(e) => Err(e.to_string()) } }
    } else {
        quote! { ::serde_json::to_value(__r).map_err(|e| e.to_string()) }
    };
    let out = quote! {
        #f

        #[allow(non_camel_case_types)]
        #vis struct #name {}
        impl #name {
            /// aus der Huelle aufrufen (Argumente als JSON-Objekt, camelCase)
            pub fn call(__app: crate::AppHandle, __args: ::serde_json::Value) -> crate::host::CmdFuture {
                ::std::boxed::Box::pin(async move {
                    #[derive(::serde::Deserialize)]
                    #[allow(non_snake_case)]
                    struct __Args { #(#fields,)* }
                    let __args = if __args.is_null() { ::serde_json::json!({}) } else { __args };
                    let __a: __Args = ::serde_json::from_value(__args).map_err(|e| format!("Argumente: {e}"))?;
                    let _ = &__a;
                    let __r = #invoke;
                    #wrap
                })
            }
        }
    };
    out.into()
}
