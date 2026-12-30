! SPDX-License-Identifier: GPL-3.0-or-later
! Distinct calls can both unpack as <...> before the session cache sees them.
character(37) function tdigi_key(message)
  implicit none
  character(37), intent(in) :: message
  integer :: a,b,c
  tdigi_key=message
  if(tdigi_bits.and.index(message,'<')>0) then
     read(tdigi_payload,'(b28,b28,b21)') a,b,c
     write(tdigi_key,'(a1,2z7.7,z6.6)') '@',a,b,c
  endif
end function
