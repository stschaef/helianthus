{-# OPTIONS --cubical --safe #-}
module Sample where

open import Cubical.Foundations.Prelude
open import Cubical.Data.Nat using (ℕ; zero; suc)

{- A block comment {- nested -} -}
data Vec {ℓ} (A : Type ℓ) : ℕ → Type ℓ where
  []  : Vec A zero
  _∷_ : ∀ {n} → A → Vec A n → Vec A (suc n)

record Pointed ℓ : Type (ℓ-suc ℓ) where
  constructor _,_
  field
    carrier : Type ℓ
    pt      : carrier

-- Line comment with "quotes"
length : ∀ {ℓ} {A : Type ℓ} {n} → Vec A n → ℕ
length []       = 0
length (x ∷ xs) = suc (length xs)

greeting : String
greeting = "hello\n\"world\""

todo : (n : ℕ) → n ≡ n
todo n = {! refl !}

other : Set₁
other = ?

λ-example : ℕ → ℕ
λ-example = λ x → x + 42
