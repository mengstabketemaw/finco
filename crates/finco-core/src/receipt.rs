//! Online receipts, which can say more than the SMS: CBE mobile banking and
//! telebirr.
//!
//! # telebirr
//!
//! Money from a bank arrives in telebirr as "from Zemen Bank", with no word
//! about who sent it. The receipt page
//! (`https://transactioninfo.ethiotelecom.et/receipt/<transaction number>`,
//! HTML) has a "Payer Name". For Zemen and CBE that is the bank again, so
//! usually nothing is learned and Review asks who it was; a receipt that
//! does name a person is used.
//!
//! # CBE
//!
//! A CBE debit SMS says only "a debit of ETB 500 has occurred" and links a
//! receipt (`https://mbreciept.cbe.com.et/<id>`). That receipt page loads
//! its details as JSON from
//! `https://Mb.cbe.com.et/api/v1/transactions/public/transaction-detail/<id>`,
//! which says who received the money:
//!
//! ```json
//! { "creditAccountHolder": "Tele Birr Settlement Account",
//!   "creditAccountNo": "E***********0162",
//!   "description": "TeleB0911223344",
//!   "platformTransactionType": "WALLET_TRANSFER", … }
//! ```
//!
//! [`apply`] fills in what the SMS left out (it never overwrites what the SMS
//! said), so a payment to your own telebirr counts as a transfer between your
//! accounts even when telebirr's own message is missing. The phone fetches
//! each receipt once (the HTTP side lives in `finco-sync`); older branch
//! receipts are PDFs and are skipped.

use anyhow::{Context, Result};
use serde::Deserialize;

use crate::parse::{mask_account, norm_phone, Kind, Parsed};
use crate::reconcile::names_only_a_bank;

pub const TELEBIRR_PAGE: &str = "https://transactioninfo.ethiotelecom.et/receipt/";

/// A receipt to look up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Receipt {
    Cbe(String),
    Telebirr(String),
}

/// The receipt-page API and the fixed headers the page itself sends.
pub const API: &str = "https://Mb.cbe.com.et/api/v1/transactions/public/transaction-detail/";
pub const HEADERS: &[(&str, &str)] = &[
    ("X-App-ID", "d1292e42-7400-49de-a2d3-9731caa4c819"),
    ("X-App-Version", "0a01980b-9859-1369-8198-59f403820000"),
];

/// Whether this message has an online receipt still to look up.
pub fn wanted(p: &Parsed) -> Option<Receipt> {
    if p.receipt_checked {
        return None;
    }
    let reference = p.reference.as_deref()?;
    match p.source.as_str() {
        // Mobile-banking receipts; branch receipts ("FT…") are PDFs.
        "cbe" if reference.starts_with("v2-") => Some(Receipt::Cbe(reference.into())),
        // Only when the message doesn't say who sent the money.
        "telebirr" if p.kind == Kind::TransferIn && p.counterparty.as_deref().is_none_or(names_only_a_bank) => {
            Some(Receipt::Telebirr(reference.into()))
        }
        _ => None,
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Detail {
    credit_account_holder: Option<String>,
    credit_account_no: Option<String>,
    description: Option<String>,
    platform_transaction_type: Option<String>,
}

/// Fill in `p` from a receipt and mark it checked.
pub fn apply(p: &mut Parsed, body: &str) -> Result<()> {
    if p.source == "telebirr" {
        apply_telebirr(p, body)
    } else {
        apply_cbe(p, body)
    }
}

fn apply_telebirr(p: &mut Parsed, html: &str) -> Result<()> {
    let re = regex::Regex::new(r"Payer Name\s*</td>\s*<td[^>]*>([^<]*)</td>").expect("valid pattern");
    // An error page comes with status 200 too. An error here leaves the
    // message unchecked, so it is looked up again later.
    let payer = re.captures(html).context("no payer on the telebirr receipt")?[1].replace("&#39;", "'").replace("&amp;", "&");
    let payer = payer.split_whitespace().collect::<Vec<_>>().join(" ");
    if !payer.is_empty() && !names_only_a_bank(&payer) {
        // Keep which bank it came through.
        if p.description.is_none() {
            p.description = p.counterparty.take();
        }
        p.counterparty = Some(payer);
    }
    p.receipt_checked = true;
    Ok(())
}

fn apply_cbe(p: &mut Parsed, json: &str) -> Result<()> {
    let d: Detail = serde_json::from_str(json).context("reading CBE receipt")?;
    let holder = d.credit_account_holder.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let text = d.description.as_deref().unwrap_or("");
    // "TeleB0911223344": the telebirr wallet the money went to.
    let wallet = text
        .strip_prefix("TeleB")
        .filter(|n| n.len() >= 9 && n.chars().all(|c| c.is_ascii_digit()))
        .map(norm_phone);
    let to_telebirr = wallet.is_some() || holder.is_some_and(|h| h.to_lowercase().contains("tele birr"));

    if p.counterparty.is_none() {
        p.counterparty = if to_telebirr { Some("telebirr".into()) } else { holder.map(str::to_string) };
    }
    if p.counterparty_account.is_none() && !to_telebirr {
        p.counterparty_account = d.credit_account_no.as_deref().map(mask_account);
    }
    if p.target_number.is_none() {
        p.target_number = wallet.clone();
    }
    if p.description.is_none() {
        p.description = d.platform_transaction_type.filter(|s| !s.is_empty()).map(|s| s.replace('_', " ").to_lowercase());
    }
    // Knowing where it went, a plain debit is a transfer.
    if p.kind == Kind::Debit && (holder.is_some() || wallet.is_some()) {
        p.kind = Kind::TransferOut;
    }
    p.receipt_checked = true;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Outcome, Parser, Sms};
    use chrono::DateTime;

    fn cbe_debit() -> Parsed {
        let body = "Dear Abebe Kebede Tesfaye A debit transaction of ETB 500.00 has occurred on your account 1********4321. \
                    Service charge of ETB 10.00 and VAT(15%) of ETB 1.50 and Disaster Recovery(5%) of 0.50 with total of ETB 512.00. \
                    Your current balance is ETB 984.42. Thanks for Banking with CBE. https://mbreciept.cbe.com.et/v2-aaaaaaaaaaaaaaaaaaaa";
        let sms = Sms { sender: "CBE", body, received_at: DateTime::parse_from_rfc3339("2026-11-07T19:54:00+03:00").unwrap() };
        match Parser::with_defaults().unwrap().parse(&sms) {
            Outcome::Parsed(p) => p,
            o => panic!("{o:?}"),
        }
    }

    // A real receipt's shape, names and numbers replaced.
    const TO_TELEBIRR: &str = r#"{"id":"FT26311AAAAA","transactionType":"ACNX","debitAccountNo":"1********4321",
        "debitAmount":"500.00","creditAccountNo":"E***********0162","paymentDetails":["TeleB0911223344"],
        "creditAccountHolder":"Tele Birr Settlement Account","debitAccountHolder":"Abebe Kebede Tesfaye",
        "isPlatformTransaction":true,"channel":"USSD","platformTransactionType":"WALLET_TRANSFER",
        "isOtherBank":false,"description":"TeleB0911223344","status":"COMPLETED"}"#;

    #[test]
    fn telebirr_top_up() {
        let mut p = cbe_debit();
        assert_eq!(wanted(&p), Some(Receipt::Cbe("v2-aaaaaaaaaaaaaaaaaaaa".into())));
        apply(&mut p, TO_TELEBIRR).unwrap();
        assert_eq!(p.kind, Kind::TransferOut);
        assert_eq!(p.counterparty.as_deref(), Some("telebirr"));
        assert_eq!(p.target_number.as_deref(), Some("0911223344"));
        assert_eq!(p.description.as_deref(), Some("wallet transfer"));
        assert!(p.receipt_checked);
        assert_eq!(wanted(&p), None, "looked up once");
    }

    #[test]
    fn transfer_to_a_person() {
        let mut p = cbe_debit();
        let json = r#"{"creditAccountHolder":"Hana Bekele Girma","creditAccountNo":"1********3414",
            "description":"for rent","platformTransactionType":"ACCOUNT_TRANSFER"}"#;
        apply(&mut p, json).unwrap();
        assert_eq!(p.kind, Kind::TransferOut);
        assert_eq!(p.counterparty.as_deref(), Some("Hana Bekele Girma"));
        assert_eq!(p.counterparty_account.as_deref(), Some("****3414"));
        assert_eq!(p.target_number, None);
    }

    #[test]
    fn never_overwrites_the_sms() {
        let mut p = cbe_debit();
        p.counterparty = Some("From the SMS".into());
        apply(&mut p, TO_TELEBIRR).unwrap();
        assert_eq!(p.counterparty.as_deref(), Some("From the SMS"));
    }

    fn telebirr_credit(from: &str) -> Parsed {
        let mut p = cbe_debit();
        p.source = "telebirr".into();
        p.kind = Kind::TransferIn;
        p.counterparty = Some(from.into());
        p.reference = Some("DJN2FFFFF2".into());
        p
    }

    // The real page's markup around the name.
    fn page(payer: &str) -> String {
        format!(
            "<tr>\n <td style=\"width: 390px;\">\n የከፋይ ስም/Payer Name\n </td>\n \
             <td style=\"text-align: left\"> {payer}</td>\n</tr><tr><td>Payer telebirr no.</td><td>0018</td></tr>"
        )
    }

    #[test]
    fn telebirr_receipt_naming_a_person_is_used() {
        let mut p = telebirr_credit("Some Bank");
        assert_eq!(wanted(&p), Some(Receipt::Telebirr("DJN2FFFFF2".into())));
        apply(&mut p, &page("Hana  Bekele Girma")).unwrap();
        assert_eq!(p.counterparty.as_deref(), Some("Hana Bekele Girma"));
        assert_eq!(p.description.as_deref(), Some("Some Bank"));
        assert_eq!(wanted(&p), None);
    }

    #[test]
    fn telebirr_receipt_naming_only_the_bank_changes_nothing() {
        let mut p = telebirr_credit("Zemen Bank");
        apply(&mut p, &page("Zemen Bank")).unwrap();
        assert_eq!(p.counterparty.as_deref(), Some("Zemen Bank"));
        assert_eq!(wanted(&p), None, "looked up once");
    }

    #[test]
    fn telebirr_error_page_is_tried_again() {
        let mut p = telebirr_credit("Zemen Bank");
        assert!(apply(&mut p, "This request is not correct").is_err());
        assert!(wanted(&p).is_some());
    }

    #[test]
    fn telebirr_messages_that_name_the_sender_need_no_receipt() {
        assert_eq!(wanted(&telebirr_credit("Hana Bekele")), None);
    }

    #[test]
    fn branch_receipts_are_skipped() {
        let mut p = cbe_debit();
        p.reference = Some("FT26272AAAAA".into());
        assert_eq!(wanted(&p), None);
    }
}
