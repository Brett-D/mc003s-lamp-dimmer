pub const VERSION: &str = "1.0.0";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action { Idle, Read, Address, RomRead, RomWrite, ConfigRead, InfoRead, EepromRead, EepromWrite, EepromErase, ConfigErase, RomErase, InfoWrite, ConfigWrite, Stock, Reset }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Token { Read, Address, RomRead, RomWrite, ConfigRead, InfoRead, EepromRead, EepromWrite, EepromErase, ConfigErase, RomErase, InfoWrite, ConfigWrite, Stock, Reset }

pub fn decode(b: &[u8]) -> Option<Token> {
    match b {
        b"Q" => Some(Token::Read), b"ADDR" => Some(Token::Address), b"ROM-READ" => Some(Token::RomRead),
        b"ARM-ROM-WORD" => Some(Token::RomWrite), b"CONFIG-READ" => Some(Token::ConfigRead),
        b"INFO-READ" => Some(Token::InfoRead), b"EEPROM-READ" => Some(Token::EepromRead),
        b"ARM-EEPROM-WRITE" => Some(Token::EepromWrite), b"ARM-EEPROM-ERASE" => Some(Token::EepromErase),
        b"ARM-CONFIG-ERASE" => Some(Token::ConfigErase), b"ARM-ROM-ERASE" => Some(Token::RomErase),
        b"ARM-INFO-WRITE" => Some(Token::InfoWrite), b"ARM-CONFIG-WRITE" => Some(Token::ConfigWrite),
        b"ARM-STOCK-ROLLBACK" => Some(Token::Stock), b"X" => Some(Token::Reset), _ => None,
    }
}

pub fn action(token: Token) -> Action {
    match token {
        Token::Read => Action::Read, Token::Address => Action::Address, Token::RomRead => Action::RomRead,
        Token::RomWrite => Action::RomWrite, Token::ConfigRead => Action::ConfigRead, Token::InfoRead => Action::InfoRead,
        Token::EepromRead => Action::EepromRead, Token::EepromWrite => Action::EepromWrite, Token::EepromErase => Action::EepromErase,
        Token::ConfigErase => Action::ConfigErase, Token::RomErase => Action::RomErase, Token::InfoWrite => Action::InfoWrite,
        Token::ConfigWrite => Action::ConfigWrite, Token::Stock => Action::Stock, Token::Reset => Action::Reset,
    }
}

pub fn destructive(token: Token) -> bool {
    matches!(token, Token::RomWrite | Token::EepromWrite | Token::EepromErase | Token::ConfigErase | Token::RomErase | Token::InfoWrite | Token::ConfigWrite | Token::Stock)
}

pub fn hex(b: &[u8]) -> Option<u16> {
    if b.is_empty() || b.len() > 4 { return None; }
    let mut value = 0u16;
    for &c in b {
        let n = match c { b'0'..=b'9' => c-b'0', b'a'..=b'f' => c-b'a'+10, b'A'..=b'F' => c-b'A'+10, _ => return None };
        value = value.checked_mul(16)?.checked_add(u16::from(n))?;
    }

    Some(value)
}

pub fn receiver_config_for_read(current: &[u16; 8], expected: &[u16; 8]) -> bool {
    if current == expected { return true; }
    let mut allowed = *expected;
    allowed[1] ^= 1;
    current == &allowed
}
