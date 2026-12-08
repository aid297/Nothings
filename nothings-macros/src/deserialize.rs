//! `#[derive(NOrmDeserialize)]` 的展开逻辑。
//!
//! 生成 `::nothings_orm::serde::Deserialize` 的 impl（需开启 ORM 的 `serde` feature）。
//! 只处理标量字段：
//! - `#[entity(column = "xxx")]` → `#[serde(rename = "xxx")]`，JSON 键与 DB 列名一致；
//! - 关联字段（has_many / belongs_to）→ `#[serde(skip)]`，JSON 不提供、用 Default 初始化；
//! - 时间/软删列不特殊处理——它们由 Repository 写入时注入，JSON 可提供可不提供。

use proc_macro2::TokenStream as TokenStream2;
use quote::quote;
use syn::punctuated::Punctuated;
use syn::{Data, DeriveInput, Expr, ExprLit, Fields, Lit, Meta, Token};

/// 从 Meta::NameValue 里取字符串字面量（与 entity.rs 同款）。
fn lit_str(value: &Expr, what: &str) -> syn::Result<String> {
    if let Expr::Lit(ExprLit {
        lit: Lit::Str(s), ..
    }) = value
    {
        Ok(s.value())
    } else {
        Err(syn::Error::new_spanned(value, format!("{what} 必须是字符串字面量")))
    }
}

pub fn expand(input: DeriveInput) -> syn::Result<TokenStream2> {
    let name = &input.ident;
    // ORM 实体是无泛型的表映射，Deserialize 派生同样不支持泛型。
    if !input.generics.params.is_empty() {
        return Err(syn::Error::new_spanned(
            name,
            "NOrmDeserialize 不支持泛型实体",
        ));
    }

    let fields = match &input.data {
        Data::Struct(s) => match &s.fields {
            Fields::Named(named) => &named.named,
            _ => {
                return Err(syn::Error::new_spanned(
                    &input.ident,
                    "NOrmDeserialize 只支持命名字段的结构体",
                ))
            }
        },
        _ => {
            return Err(syn::Error::new_spanned(
                &input.ident,
                "NOrmDeserialize 只支持结构体",
            ))
        }
    };

    let mut field_tokens = Vec::with_capacity(fields.len());
    let mut field_idents = Vec::with_capacity(fields.len());
    for field in fields {
        let ident = field.ident.as_ref().unwrap();
        let ty = &field.ty;
        field_idents.push(ident);
        let mut column: Option<String> = None;
        let mut is_relation = false;

        for attr in &field.attrs {
            if !attr.path().is_ident("entity") {
                continue;
            }
            let metas =
                attr.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)?;
            for meta in metas {
                match meta {
                    Meta::NameValue(nv) if nv.path.is_ident("column") => {
                        column = Some(lit_str(&nv.value, "column")?);
                    }
                    Meta::NameValue(nv)
                        if nv.path.is_ident("has_many") || nv.path.is_ident("belongs_to") =>
                    {
                        is_relation = true;
                        let _ = lit_str(&nv.value, "关联名")?;
                    }
                    _ => {}
                }
            }
        }

        if is_relation {
            field_tokens.push(quote! { #[serde(skip)] #ident: #ty });
        } else if let Some(col) = column {
            field_tokens.push(quote! { #[serde(rename = #col)] #ident: #ty });
        } else {
            field_tokens.push(quote! { #ident: #ty });
        }
    }

    Ok(quote! {
        impl<'de> ::nothings_orm::serde::Deserialize<'de> for #name {
            fn deserialize<__D>(
                __deserializer: __D,
            ) -> ::core::result::Result<Self, __D::Error>
            where
                __D: ::nothings_orm::serde::Deserializer<'de>,
            {
                // serde derive 生成的代码以 `serde` 路径引用，这里把 re-export 别名为 serde。
                use ::nothings_orm::serde as serde;

                #[derive(serde::Deserialize)]
                struct __Generated {
                    #(#field_tokens),*
                }

                let __gen = __Generated::deserialize(__deserializer)?;
                ::core::result::Result::Ok(Self {
                    #(#field_idents: __gen.#field_idents),*
                })
            }
        }
    })
}
