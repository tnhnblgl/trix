//! `#[tauri::command]` does nothing here: there is no window that could call one.

use proc_macro::TokenStream;

#[proc_macro_attribute]
pub fn command(_: TokenStream, function: TokenStream) -> TokenStream {
    function
}
